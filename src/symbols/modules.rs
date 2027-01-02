//! Rust module paths from the source tree.
//!
//! `pub(in crate::ui)` is a path, and the parse already has the segments. This
//! walk is the part a name lookup cannot do: `crate`, `self`, and `super`
//! plus `mod` items and `#[path]`. Scoped calls also follow named function
//! re-exports. Macros, conditional compilation and glob imports stay with
//! rust-analyzer, and only after the project is trusted.
//!
//! The module walk, receiver analysis and reference highlighting share one
//! temporary Rust tree per file. Only the derived data survives indexing.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use reviewable_model::NONE;
use reviewable_model::model::REF_CALL;
use reviewable_model::model::REF_READ;
use reviewable_model::model::REF_VALUE;
use tree_sitter::Node;
use tree_sitter::Parser;

use crate::analysis::AnalyzerKind;

use super::Symbol;
use super::packed::SpanIndex;
use super::packed::byte_on_line;
use super::packed::line_of_byte;

const PROVIDER_QUERY_CAP: usize = 2_000;
const PROVIDER_CALL_QUERY_CAP: usize = 2_000;

#[derive(Clone, Debug)]
pub(crate) struct AnalysisQuery {
    pub(crate) macro_call: bool,
    pub(crate) file: String,
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) name: String,
}

#[derive(Clone, Debug)]
pub(crate) struct SemanticLink {
    pub(crate) file: String,
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) target_file: String,
    pub(crate) target_line: u32,
    /// Rust name selection column, when the server supplied an exact range.
    pub(crate) target_utf16: Option<u32>,
    pub(crate) target_name: String,
}

#[derive(Clone, Debug)]
pub(super) struct ResolvedCall {
    pub(super) caller_index: usize,
    pub(super) target_index: usize,
    pub(super) path: String,
    pub(super) start: u32,
    pub(super) end: u32,
    pub(super) value: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum SpanTarget {
    Indexed(usize),
    Module(usize),
}

#[derive(Clone, Debug, Default)]
pub(super) struct ModuleIndex {
    module_symbols: Vec<Symbol>,
    module_spans: Vec<SpanHit>,
    syntax_spans: Vec<SpanHit>,
    /// Calls whose syntax rules out a provisional match by name.
    rejected_calls: HashMap<String, Vec<(u32, u32)>>,
    syntax_calls: Vec<ResolvedCall>,
    semantic_spans: Vec<SpanHit>,
    semantic_calls: Vec<ResolvedCall>,
    queries: Vec<AnalysisQuery>,
    swift_queries: Vec<AnalysisQuery>,
    providers: BTreeSet<AnalyzerKind>,
    has_swift_links: bool,
    semantic_links: BTreeMap<(AnalyzerKind, String, u32), SemanticLink>,
    /// Function name bytes that carry `#[test]`, `#[tokio::test]`, or `#[async_std::test]`.
    test_names: HashMap<String, HashSet<u32>>,
    receiver_bytes: HashMap<String, Vec<u32>>,
}

#[derive(Clone, Debug)]
pub(super) struct SpanHit {
    pub(super) file: String,
    pub(super) start: u32,
    pub(super) end: u32,
    pub(super) target: SpanTarget,
}

impl super::SymbolIndex {
    /// Module paths can lead to the beginning of another file, with no
    /// declaration token there. Several inline modules can share one line.
    pub(crate) fn module_destination(&self, address: &str, name: &str) -> Option<&Symbol> {
        self.modules
            .module_symbols
            .iter()
            .find(|symbol| symbol.address == address && symbol.name == name)
    }

    /// Rust receiver occurrences are hover targets even without a jump destination.
    pub(crate) fn rust_receiver_at(&self, path: &str, line: u32, column: u32) -> bool {
        let Some(bytes) = self.modules.receiver_bytes.get(path) else {
            return false;
        };
        self.packed(path).is_some_and(|file| {
            let byte = super::packed::byte_on_line(file, line, column);
            bytes.binary_search(&byte).is_ok()
        })
    }

    pub(super) fn attach_modules(
        &mut self,
        manifests: &BTreeMap<String, String>,
        oid: Option<&str>,
        cancel: &AtomicBool,
    ) {
        let mut rust_files: Vec<_> = self
            .files
            .iter()
            .filter(|file| file.grammar == "rust")
            .collect();
        rust_files.sort_by_key(|file| &file.path);
        let Some(parsed) = parse_rust_files(&rust_files, cancel) else {
            return;
        };
        let indexed_fn_names: HashSet<&str> = self
            .symbols
            .iter()
            .filter(|symbol| symbol.is_function())
            .map(|symbol| symbol.name.as_str())
            .collect();
        let built = build_modules(
            manifests,
            (&parsed.present, parsed.infos),
            &indexed_fn_names,
            &parsed.trees,
            self,
            cancel,
        );
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        self.highlights = std::sync::Arc::new(super::references::highlights(
            &self.files,
            parsed.trees,
            cancel,
        ));
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let mut syntax_spans = built.syntax_spans;
        // Apply project-dependent bindings only to this snapshot. Blob and
        // tree archives must remain reusable with different crate roots.
        let tree = std::sync::Arc::make_mut(&mut self.tree);
        self.modules.rejected_calls.clear();
        for (slot, target) in built.module_calls {
            let call = &mut tree.calls[slot];
            if target.is_none() && (call.value || !call.target.is_empty()) {
                self.modules
                    .rejected_calls
                    .entry(tree.paths[crate::idx(call.path_index)].clone())
                    .or_default()
                    .push((call.start, call.end));
            }
            call.target.clear();
            call.candidates.clear();
            if let Some(target) = target {
                let symbol = &self.symbols[target];
                if let Some((_, fragment)) = symbol.address.rsplit_once('#') {
                    call.target = format!("{}#{fragment}", symbol.path);
                }
                syntax_spans.push(SpanHit {
                    file: tree.paths[crate::idx(call.path_index)].clone(),
                    start: call.start,
                    end: call.end,
                    target: SpanTarget::Indexed(target),
                });
            }
        }
        self.modules.module_symbols = built.symbols;
        for module in &mut self.modules.module_symbols {
            module.address = reviewable_model::line_address(oid, &module.path, module.start_line);
        }
        self.modules.module_spans = built.spans;
        self.modules.syntax_spans = syntax_spans;
        group_by_file(&mut self.modules.module_spans);
        group_by_file(&mut self.modules.syntax_spans);
        self.modules.syntax_calls = built.syntax_calls;
        self.modules.queries = built.queries;
        self.modules.providers = self
            .files
            .iter()
            .filter_map(|f| AnalyzerKind::for_grammar(&f.grammar))
            .collect();
        self.modules.swift_queries = self.provider_queries(AnalyzerKind::Swift);
        self.modules.test_names = built.tests;
        self.modules.receiver_bytes = built.receiver_bytes;
        self.modules.has_swift_links = false;
        self.modules.semantic_links.clear();
        self.modules.semantic_spans.clear();
        self.modules.semantic_calls.clear();
    }

    /// `symbol_index` is a `#[test]` function, including `tokio::test` and `async_std::test`.
    pub(super) fn name_byte_is_test(&self, symbol_index: usize) -> bool {
        let Some(&(file_index, packed_id)) = self.origin.get(symbol_index) else {
            return false;
        };
        let Some(file) = self.files.get(crate::idx(file_index)) else {
            return false;
        };
        let Some(packed) = file.model.symbols.get(crate::idx(packed_id)) else {
            return false;
        };
        self.modules
            .test_names
            .get(&file.path)
            .is_some_and(|bytes| bytes.contains(&packed.name_byte))
    }

    pub(crate) fn symbol_is_test(&self, symbol: &Symbol) -> bool {
        let slot = self.symbol_index_by_address(&symbol.address).or_else(|| {
            self.function_index_matching(&symbol.path, symbol.start_line, &symbol.name)
        });
        slot.is_some_and(|index| self.name_byte_is_test(index))
    }

    pub(crate) fn semantic_queries(&self) -> &[AnalysisQuery] {
        &self.modules.queries
    }

    pub(crate) fn swift_queries(&self) -> &[AnalysisQuery] {
        &self.modules.swift_queries
    }

    pub(crate) fn has_rust_sources(&self) -> bool {
        self.files.iter().any(|file| file.grammar == "rust")
    }

    pub(crate) fn has_swift_sources(&self) -> bool {
        self.has_provider(AnalyzerKind::Swift)
    }

    pub(crate) fn has_swift_links(&self) -> bool {
        self.modules.has_swift_links
    }

    pub(crate) fn has_provider(&self, kind: AnalyzerKind) -> bool {
        self.modules.providers.contains(&kind)
    }
    pub(crate) fn provider_sources(&self, kind: AnalyzerKind) -> Vec<(String, String)> {
        self.files
            .iter()
            .filter(|f| AnalyzerKind::for_grammar(&f.grammar) == Some(kind))
            .map(|f| (f.path.clone(), f.source.clone()))
            .collect()
    }
    pub(crate) fn provider_queries(&self, kind: AnalyzerKind) -> Vec<AnalysisQuery> {
        harvest_queries(self, kind)
    }
    pub(crate) fn rust_sources(&self) -> Vec<(String, String)> {
        self.files
            .iter()
            .filter(|file| file.grammar == "rust")
            .map(|file| (file.path.clone(), file.source.clone()))
            .collect()
    }

    pub(crate) fn swift_sources(&self) -> Vec<(String, String)> {
        self.files
            .iter()
            .filter(|file| file.grammar == "swift")
            .map(|file| (file.path.clone(), file.source.clone()))
            .collect()
    }

    pub(crate) fn has_semantic(&self, provider: AnalyzerKind) -> bool {
        self.modules
            .semantic_links
            .keys()
            .any(|(kind, _, _)| *kind == provider)
    }

    #[cfg(test)]
    pub(crate) fn replace_semantic(&mut self, provider: AnalyzerKind, links: Vec<SemanticLink>) {
        self.replace_semantic_cancellable(provider, links, &AtomicBool::new(false));
    }

    /// A provider publishes a complete set for this index. An empty response
    /// removes stale links while preserving other providers' contributions.
    /// Cancelled copies belong to the worker and must never be published.
    pub(crate) fn replace_semantic_cancellable(
        &mut self,
        provider: AnalyzerKind,
        links: Vec<SemanticLink>,
        cancel: &AtomicBool,
    ) {
        let previous = self.modules.semantic_links.len();
        self.modules
            .semantic_links
            .retain(|(owner, _, _), _| *owner != provider);
        if links.is_empty() && self.modules.semantic_links.len() == previous {
            return;
        }
        for link in links {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            self.modules
                .semantic_links
                .insert((provider, link.file.clone(), link.start), link);
        }
        self.rebuild_semantic(cancel);
    }

    #[cfg(test)]
    pub(crate) fn clear_semantic(&mut self) {
        self.modules.has_swift_links = false;
        self.modules.semantic_links.clear();
        self.modules.semantic_spans.clear();
        self.modules.semantic_calls.clear();
        self.rebuild_call_graph();
        self.revision = self.revision.saturating_add(1);
    }

    fn rebuild_semantic(&mut self, cancel: &AtomicBool) {
        self.modules.has_swift_links = false;
        self.modules.semantic_spans.clear();
        self.modules.semantic_calls.clear();
        let macro_calls: HashMap<_, _> = self
            .modules
            .queries
            .iter()
            .filter(|q| q.macro_call)
            .map(|q| ((q.file.as_str(), q.start), q))
            .collect();
        let mut calls = None;
        for ((provider, _, _), link) in &self.modules.semantic_links {
            let macro_call = macro_calls
                .get(&(link.file.as_str(), link.start))
                .copied()
                .filter(|q| {
                    *provider == AnalyzerKind::Rust
                        && q.end == link.end
                        && q.name == link.target_name
                });
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let Some(target_index) = self.match_indexed_symbol(link) else {
                continue;
            };
            self.modules.has_swift_links |= self
                .file_at
                .get(&link.file)
                .and_then(|&index| self.files.get(index))
                .is_some_and(|file| file.grammar == "swift");
            if self.symbols[target_index].is_function()
                && let Some((caller_index, start, end, value)) =
                    self.call_site_at(&link.file, link.start, macro_call, &mut calls)
            {
                self.modules.semantic_calls.push(ResolvedCall {
                    caller_index,
                    target_index,
                    path: link.file.clone(),
                    start,
                    end,
                    value,
                });
            }
            self.modules.semantic_spans.push(SpanHit {
                file: link.file.clone(),
                start: link.start,
                end: link.end,
                target: SpanTarget::Indexed(target_index),
            });
        }
        group_by_file(&mut self.modules.semantic_spans);
        self.rebuild_call_graph_cancellable(cancel);
        self.revision = self.revision.saturating_add(1);
    }

    pub(super) fn module_targets(&self) -> HashMap<(&str, u32), usize> {
        self.modules
            .module_spans
            .iter()
            .filter_map(|span| match span.target {
                SpanTarget::Indexed(index) => Some(((span.file.as_str(), span.start), index)),
                SpanTarget::Module(_) => None,
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn semantic_target_count(&self) -> usize {
        self.modules.semantic_spans.len()
    }

    pub(super) fn semantic_spans(&self) -> &[SpanHit] {
        &self.modules.semantic_spans
    }

    pub(super) fn syntax_calls(&self) -> &[ResolvedCall] {
        &self.modules.syntax_calls
    }

    pub(super) fn semantic_calls(&self) -> &[ResolvedCall] {
        &self.modules.semantic_calls
    }

    pub(super) fn extra_calls(&self) -> Vec<&ResolvedCall> {
        let mut out: Vec<&ResolvedCall> = self.modules.semantic_calls.iter().collect();
        let semantic_sites: HashSet<(&str, u32)> = self
            .modules
            .semantic_spans
            .iter()
            .map(|span| (span.file.as_str(), span.start))
            .chain(
                self.modules
                    .semantic_calls
                    .iter()
                    .map(|call| (call.path.as_str(), call.start)),
            )
            .collect();
        for call in &self.modules.syntax_calls {
            if !semantic_sites.contains(&(call.path.as_str(), call.start)) {
                out.push(call);
            }
        }
        out
    }

    // Use the name column when multiple declarations share a line. We may
    // augment an exact, unique declaration in this index, never manufacture
    // a target from a same-named comment, a signature range, or a substring.
    fn match_indexed_symbol(&self, selection: &SemanticLink) -> Option<usize> {
        let path = &selection.target_file;
        let line = selection.target_line;
        let name = &selection.target_name;
        let mut matches = self.by_name.get(name)?.iter().copied().filter(|&index| {
            self.symbols[index].path == *path && self.symbol_name_line(index) == Some(line)
        });
        let first = matches.next()?;
        let Some(second) = matches.next() else {
            return Some(first);
        };
        // A function and its parameter can share the same spelling and line.
        // Never infer the intended one from kind or declaration order.
        let column = crate::idx(selection.target_utf16?);
        let file = &self.files[*self.file_at.get(path)?];
        let start = super::packed::line_start(&file.model, line);
        let text = self.line_text(path, line)?;
        let mut exact = [first, second].into_iter().chain(matches).filter(|&slot| {
            let offset = self.name_byte(slot).saturating_sub(start);
            text.get(..crate::idx(offset))
                .is_some_and(|prefix| prefix.encode_utf16().count() == column)
        });
        let only = exact.next()?;
        exact.next().is_none().then_some(only)
    }

    fn symbol_name_line(&self, symbol_index: usize) -> Option<u32> {
        let (file_index, packed_id) = self.origin.get(symbol_index).copied()?;
        let file = self.files.get(crate::idx(file_index))?;
        let packed = file.model.symbols.get(crate::idx(packed_id))?;
        Some(line_of_byte(&file.model, packed.name_byte))
    }

    fn call_site_at(
        &self,
        path: &str,
        byte: u32,
        macro_call: Option<&AnalysisQuery>,
        calls: &mut Option<(usize, SpanIndex<usize>)>,
    ) -> Option<(usize, u32, u32, bool)> {
        let file_index = *self.file_at.get(path)?;
        let file = self.files.get(file_index)?;
        if calls.as_ref().is_none_or(|(id, _)| *id != file_index) {
            let sites = file
                .model
                .sites
                .iter()
                .enumerate()
                .filter(|(_, site)| matches!(site.ref_kind, REF_CALL | REF_VALUE))
                .map(|(i, site)| (site.start, site.end, i));
            *calls = Some((file_index, SpanIndex::new(sites)));
        }
        let (_, spans) = calls.as_ref()?;
        let site = if let Some(query) = macro_call {
            file.model.sites.iter().find(|site| {
                site.ref_kind == REF_READ && site.start == query.start && site.end == query.end
            })?
        } else {
            &file.model.sites[spans.first(byte)?]
        };
        if site.origin == NONE {
            return None;
        }
        let file_id = u32::try_from(file_index).ok()?;
        let caller_index = self.symbol_position(file_id, site.origin)?;
        if !self
            .symbols
            .get(caller_index)
            .is_some_and(Symbol::is_function)
        {
            return None;
        }
        Some((
            caller_index,
            site.start,
            site.end,
            site.ref_kind == REF_VALUE,
        ))
    }

    pub(super) fn rejected_call(&self, file: &str, byte: u32) -> bool {
        self.modules
            .rejected_calls
            .get(file)
            .is_some_and(|spans| super::packed::span_hit(spans, byte))
    }

    /// A module path, typed Rust call, or rust-analyzer hit covering this column, tightest first.
    ///
    /// Semantic hits win, so a trusted index can replace a module walk without
    /// removing it. `column` is the byte offset of the name on `line`.
    pub(super) fn linked_symbol(
        &self,
        file: &str,
        line: Option<u32>,
        column: Option<u32>,
    ) -> Option<&Symbol> {
        let column = column?;
        let line = line?;
        let packed = self.packed(file)?;
        let byte = byte_on_line(packed, line, column);
        symbol_covering(&self.modules.semantic_spans, &self.symbols, &[], file, byte)
            .or_else(|| {
                symbol_covering(
                    &self.modules.syntax_spans,
                    &self.symbols,
                    &self.modules.module_symbols,
                    file,
                    byte,
                )
            })
            .or_else(|| {
                symbol_covering(
                    &self.modules.module_spans,
                    &self.symbols,
                    &self.modules.module_symbols,
                    file,
                    byte,
                )
            })
    }
}

// Keep equal-width ties in their original order within each file.
fn group_by_file(spans: &mut [SpanHit]) {
    spans.sort_by(|a, b| a.file.cmp(&b.file));
}

fn symbol_covering<'a>(
    spans: &[SpanHit],
    indexed: &'a [Symbol],
    synthetic: &'a [Symbol],
    file: &str,
    byte: u32,
) -> Option<&'a Symbol> {
    let mut best: Option<(u32, SpanTarget)> = None;
    let first = spans.partition_point(|span| span.file.as_str() < file);
    for span in &spans[first..] {
        if span.file != file {
            break;
        }
        if byte < span.start || byte >= span.end {
            continue;
        }
        let width = span.end.saturating_sub(span.start);
        if best.is_none_or(|(seen, _)| width < seen) {
            best = Some((width, span.target));
        }
    }
    match best?.1 {
        SpanTarget::Indexed(index) => indexed.get(index),
        SpanTarget::Module(index) => synthetic.get(index),
    }
}

pub(crate) fn is_path_keyword(name: &str) -> bool {
    matches!(name, "crate" | "self" | "super")
}

struct Built {
    syntax_calls: Vec<ResolvedCall>,
    syntax_spans: Vec<SpanHit>,
    module_calls: Vec<(usize, Option<usize>)>,
    symbols: Vec<Symbol>,
    spans: Vec<SpanHit>,
    queries: Vec<AnalysisQuery>,
    tests: HashMap<String, HashSet<u32>>,
    receiver_bytes: HashMap<String, Vec<u32>>,
}

struct Mod {
    parent: Option<usize>,
    children: BTreeMap<String, usize>,
    inline: bool,
    target_file: String,
    target_line: u32,
    target_name: String,
    body_file: String,
    body_start: u32,
    body_end: u32,
    child_dir: String,
}

struct Decl {
    name: String,
    name_start: u32,
    name_line: u32,
    path_attr: Option<String>,
    inline: bool,
    body_start: u32,
    body_end: u32,
    children: Vec<Self>,
}

struct RawPath {
    file: String,
    at: u32,
    segments: Vec<Seg>,
}

struct Seg {
    kind: SegKind,
    start: u32,
    end: u32,
    name: String,
}

enum SegKind {
    Crate,
    SelfKw,
    Super,
    Name,
}

/// A bare type name binds in the innermost block or module that
/// declares or explicitly imports it. Items are visible before declaration.
struct TypeBinding {
    at: u32,
    scope: std::ops::Range<u32>,
    target: TypeTarget,
    shadows_module: bool,
}

enum TypeTarget {
    Opaque,
    AbsoluteImport,
    Declaration(u32),
    Import {
        module: Option<usize>,
        original: String,
    },
}

#[derive(Default)]
struct FileInfo {
    field_types: HashMap<u32, FieldPath>,
    derived_defaults: HashSet<u32>,
    uncertain_defaults: Vec<RawPath>,
    returns: HashMap<u32, ReturnPath>,
    receiver_methods: HashSet<u32>,
    impl_owners: HashMap<u32, RawPath>,
    self_owners: HashMap<u32, RawPath>,
    self_factories: HashSet<u32>,
    // Parameter name byte -> declared type, receiver byte -> dotted field.
    parameters: HashMap<u32, RawPath>,
    fields: HashMap<u32, Seg>,
    self_fields: Vec<(RawPath, Vec<Seg>)>,
    imports: Vec<Import>,
    local_items: HashMap<String, Vec<std::ops::Range<u32>>>,
    bindings: HashMap<String, Vec<TypeBinding>>,
    source_len: u32,
    mods: Vec<Decl>,
    paths: Vec<RawPath>,
    uses: Vec<AnalysisQuery>,
    methods: Vec<AnalysisQuery>,
    macro_calls: Vec<u32>,
    tests: Vec<u32>,
    receiver_bytes: Vec<u32>,
}

impl FileInfo {
    fn visible_type(&self, name: &str, raw: &RawPath, mods: &ModuleTree) -> Option<&TypeTarget> {
        self.visible_binding(name, &raw.file, raw.at, mods)
    }

    fn visible_binding(
        &self,
        name: &str,
        file: &str,
        at: u32,
        mods: &ModuleTree,
    ) -> Option<&TypeTarget> {
        self.nearest_binding(name, file, at, mods)
            .map(|b| &b.target)
    }

    fn nearest_binding(
        &self,
        name: &str,
        file: &str,
        at: u32,
        mods: &ModuleTree,
    ) -> Option<&TypeBinding> {
        let visible = self
            .bindings
            .get(name)?
            .iter()
            .filter(|binding| binding.scope.contains(&at));
        let nearest = visible
            .clone()
            .min_by_key(|binding| binding.scope.end - binding.scope.start)?;
        if visible
            .filter(|binding| binding.scope == nearest.scope)
            .count()
            != 1
        {
            return None;
        }
        // A child module does not inherit its parent's unqualified names.
        if mods.at(file, nearest.at) != mods.at(file, at) {
            return None;
        }
        Some(nearest)
    }
}

struct ParsedRust<'a> {
    present: BTreeSet<String>,
    infos: BTreeMap<String, FileInfo>,
    trees: Vec<(&'a str, &'a str, tree_sitter::Tree)>,
}

fn parse_rust_files<'a>(
    files: &[&'a std::sync::Arc<super::IndexedSource>],
    cancel: &AtomicBool,
) -> Option<ParsedRust<'a>> {
    let parsed = crate::parallel::map(
        files.iter().copied(),
        cancel,
        |parser: &mut Option<Parser>, file| {
            if parser.is_none() {
                let mut rust = Parser::new();
                rust.set_language(&tree_sitter_rust::LANGUAGE.into()).ok()?;
                *parser = Some(rust);
            }
            let source = file.source.as_str();
            let tree = parser.as_mut()?.parse(source, None)?;
            let mut info = FileInfo {
                source_len: u32::try_from(source.len()).unwrap_or(u32::MAX),
                mods: extract_mods(tree.root_node(), source),
                ..FileInfo::default()
            };
            harvest(
                tree.root_node(),
                source,
                &file.path,
                &mut info,
                &mut Vec::new(),
            );
            Some((
                (file.path.clone(), info),
                (file.path.as_str(), source, tree),
            ))
        },
        |_| {},
    )?;
    let (infos, trees) = parsed.into_iter().flatten().unzip();
    Some(ParsedRust {
        present: files.iter().map(|file| file.path.clone()).collect(),
        infos,
        trees,
    })
}

type LibraryRoots = HashMap<usize, (String, usize)>;

fn module_tree(
    manifests: &BTreeMap<String, String>,
    present: &BTreeSet<String>,
    infos: &BTreeMap<String, FileInfo>,
) -> (ModuleTree, LibraryRoots) {
    let mut mods = Vec::new();
    let mut claimed = HashSet::new();
    let roots = crate_roots(manifests, present);
    let mut root_ids = HashMap::new();
    for root_file in roots.files {
        if !claimed.insert(root_file.clone()) {
            continue;
        }
        let Some(info) = infos.get(&root_file) else {
            continue;
        };
        let id = mods.len();
        root_ids.insert(root_file.clone(), id);
        mods.push(Mod {
            parent: None,
            children: BTreeMap::new(),
            inline: false,
            target_file: root_file.clone(),
            target_line: 1,
            target_name: "crate".to_owned(),
            body_file: root_file.clone(),
            body_start: 0,
            body_end: info.source_len,
            child_dir: child_dir(&root_file, ModuleFileKind::CrateRoot),
        });
        attach_decls(&mut mods, id, &info.mods, infos, present, &mut claimed);
    }

    let libraries = roots
        .libraries
        .into_iter()
        .filter_map(|(bin, (name, lib))| Some((*root_ids.get(&bin)?, (name, *root_ids.get(&lib)?))))
        .collect();
    (ModuleTree::new(mods), libraries)
}

// Queue after the module walk. That walk can validate a previously
// ambiguous call or reject a previously unique display-name match.
fn unresolved_calls(
    index: &super::SymbolIndex,
    rust_files: &BTreeSet<String>,
    syntax_resolved: &HashSet<(&str, u32)>,
    indexed_fn_names: &HashSet<&str>,
    module_calls: &[(usize, Option<usize>)],
    cancel: &AtomicBool,
) -> Option<Vec<AnalysisQuery>> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let targets: HashMap<_, _> = module_calls.iter().copied().collect();
    let mut unresolved_calls = Vec::new();
    for (slot, call) in index.tree.calls.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if targets
            .get(&slot)
            .map_or(!call.target.is_empty(), Option::is_some)
            || !indexed_fn_names.contains(call.name.as_str())
        {
            continue;
        }
        let Some(path) = index.tree.paths.get(crate::idx(call.path_index)) else {
            continue;
        };
        if !rust_files.contains(path) || syntax_resolved.contains(&(path.as_str(), call.start)) {
            continue;
        }
        unresolved_calls.push(AnalysisQuery {
            macro_call: false,
            file: path.clone(),
            start: call.start,
            end: call.end,
            name: call.name.clone(),
        });
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    unresolved_calls.sort_by(|left, right| {
        left.file
            .cmp(&right.file)
            .then_with(|| left.start.cmp(&right.start))
    });

    Some(unresolved_calls)
}

fn queue_macro_calls(
    infos: &BTreeMap<String, FileInfo>,
    index: &super::SymbolIndex,
    indexed_fn_names: &HashSet<&str>,
    queries: &mut Vec<AnalysisQuery>,
    seen: &mut HashSet<(String, u32)>,
    cancel: &AtomicBool,
) {
    // Only inspect opaque tokens here. Calls already
    // extracted from known expression macros follow the normal path above.
    for (file, info) in infos {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if info.macro_calls.is_empty() {
            continue;
        }
        let Some(model) = index.packed(file) else {
            continue;
        };
        // The harvest visits identifiers in source order. Store just byte
        // offsets until a candidate survives syntax resolution.
        for site in &model.sites {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if site.ref_kind != REF_READ
                || site.origin == NONE
                || info.macro_calls.binary_search(&site.start).is_err()
            {
                continue;
            }
            let Some(name) = model.strings.get(crate::idx(site.name)) else {
                continue;
            };
            if indexed_fn_names.contains(name.as_str()) {
                push_query(
                    queries,
                    seen,
                    AnalysisQuery {
                        macro_call: true,
                        file: file.clone(),
                        start: site.start,
                        end: site.end,
                        name: name.clone(),
                    },
                );
            }
        }
    }
}

fn bind_import_types(mods: &ModuleTree, file: &str, info: &mut FileInfo) {
    for import in &info.imports {
        let owner = mods.at(file, import.at);
        import
            .tree
            .bind_types(mods, owner, None, import, &mut info.bindings);
    }
}

fn build_modules(
    manifests: &BTreeMap<String, String>,
    (present, mut infos): (&BTreeSet<String>, BTreeMap<String, FileInfo>),
    indexed_fn_names: &HashSet<&str>,
    trees: &[(&str, &str, tree_sitter::Tree)],
    index: &super::SymbolIndex,
    cancel: &AtomicBool,
) -> Built {
    let (mods, libraries) = module_tree(manifests, present, &infos);
    let mut symbols = Vec::new();
    let mut spans = Vec::new();
    let mut queries = Vec::new();
    let mut seen = HashSet::new();
    for (file, info) in &mut infos {
        if cancel.load(Ordering::Relaxed) {
            return empty_built();
        }
        bind_import_types(&mods, file, info);
    }
    let types = TypePaths::new(index, &mods, &infos, cancel);
    let module_calls = module_calls(index, &mods, &infos, &libraries, &types, &mut spans, cancel);
    // Resolve constructors first. Receiver inference must respect imports
    // and any provisional targets rejected by the module walk.
    let factories = factory_sites(index, &types, &mods, &infos, &module_calls, cancel);
    let context = ReceiverContext {
        paths: &types,
        mods: &mods,
        infos: &infos,
    };
    let (syntax_calls, syntax_spans) =
        super::rust_types::resolve_rust_method_calls(index, trees, &factories, &context, cancel);
    let syntax_resolved: HashSet<(&str, u32)> = syntax_calls
        .iter()
        .map(|call| (call.path.as_str(), call.start))
        .collect();
    let Some(unresolved_calls) = unresolved_calls(
        index,
        present,
        &syntax_resolved,
        indexed_fn_names,
        &module_calls,
        cancel,
    ) else {
        return empty_built();
    };
    // Queue unresolved calls to repo-defined functions first so `use` imports
    // and stdlib method calls never starve call-graph resolution.
    for query in unresolved_calls {
        if cancel.load(Ordering::Relaxed) {
            return empty_built();
        }
        push_query(&mut queries, &mut seen, query);
    }
    queue_macro_calls(
        &infos,
        index,
        indexed_fn_names,
        &mut queries,
        &mut seen,
        cancel,
    );
    for (file, info) in &infos {
        if cancel.load(Ordering::Relaxed) {
            return empty_built();
        }
        if let Some(model) = index.packed(file) {
            types.link_fields(model, info, &mods, &mut spans);
        }
        for raw in &info.paths {
            if let Some(pair) = types.resolve_member(raw, &mods, info) {
                spans.extend(pair);
            }
            if matches!(
                raw.segments.first().map(|seg| &seg.kind),
                Some(SegKind::Name)
            ) {
                continue;
            }
            resolve_path(
                raw,
                &mods,
                &mut symbols,
                &mut spans,
                &mut queries,
                &mut seen,
            );
        }
        for ident in &info.uses {
            push_query(&mut queries, &mut seen, ident.clone());
        }
    }
    for info in infos.values() {
        for ident in &info.methods {
            if cancel.load(Ordering::Relaxed) {
                return empty_built();
            }
            if !indexed_fn_names.contains(ident.name.as_str()) {
                continue;
            }
            push_query(&mut queries, &mut seen, ident.clone());
        }
    }
    let tests = infos
        .iter()
        .filter(|(_, info)| !info.tests.is_empty())
        .map(|(path, info)| (path.clone(), info.tests.iter().copied().collect()))
        .collect();
    Built {
        syntax_calls,
        syntax_spans,
        module_calls,
        symbols,
        spans,
        queries,
        tests,
        receiver_bytes: infos
            .into_iter()
            .filter(|(_, info)| !info.receiver_bytes.is_empty())
            .map(|(path, info)| (path, info.receiver_bytes))
            .collect(),
    }
}

// Preserve grouped paths as a tree so a long shared prefix is stored and
// walked only once, even when it introduces thousands of names.
struct Import {
    at: u32,
    scope: std::ops::Range<u32>,
    module_level: bool,
    tree: Export,
}

#[derive(Clone, Copy)]
enum ImportRoot {
    Relative,
    Absolute,
}

struct Export {
    root: ImportRoot,
    prefix: Vec<Seg>,
    item: ExportItem,
}

enum ExportItem {
    SelfImport(Option<String>),
    Group(Vec<Export>),
    Name { original: String, exposed: String },
}

type ValueKey<'a> = (usize, &'a str);
type Exports<'a> = HashMap<ValueKey<'a>, Vec<ValueKey<'a>>>;

impl Export {
    // Walk shared prefixes once. An unresolved import still shadows outer names.
    fn bind_types(
        &self,
        mods: &ModuleTree,
        start: Option<usize>,
        parent: Option<(Option<usize>, &str)>,
        import: &Import,
        bindings: &mut HashMap<String, Vec<TypeBinding>>,
    ) {
        let mut parent = parent;
        let mut module = start;
        for seg in &self.prefix {
            // For `a::Event::{self as E, Stop}`, E binds Event in a even
            // though Event is a type and cannot be walked as a module.
            parent = Some((module, &seg.name));
            module = module.and_then(|cursor| step_module(mods, cursor, seg));
        }
        let (module, original, exposed) = match &self.item {
            ExportItem::Group(children) => {
                for child in children {
                    child.bind_types(mods, module, parent, import, bindings);
                }
                return;
            }
            ExportItem::SelfImport(alias) => {
                let Some((owner, name)) = parent else { return };
                (owner, name, alias.as_deref().unwrap_or(name))
            }
            ExportItem::Name { original, exposed } => (module, original.as_str(), exposed.as_str()),
        };
        bindings
            .entry(exposed.to_owned())
            .or_default()
            .push(TypeBinding {
                shadows_module: true,
                at: import.at,
                scope: import.scope.clone(),
                target: if matches!(self.root, ImportRoot::Absolute) {
                    TypeTarget::AbsoluteImport
                } else {
                    TypeTarget::Import {
                        module,
                        original: original.to_owned(),
                    }
                },
            });
    }

    fn register<'a>(
        &'a self,
        mods: &ModuleTree,
        owner: usize,
        start: usize,
        exports: &mut Exports<'a>,
    ) {
        if matches!(self.root, ImportRoot::Absolute) {
            return;
        }
        let Some(module) = self
            .prefix
            .iter()
            .try_fold(start, |cursor, seg| step_module(mods, cursor, seg))
        else {
            return;
        };
        match &self.item {
            ExportItem::SelfImport(_) => {}
            ExportItem::Group(children) => {
                for child in children {
                    child.register(mods, owner, module, exports);
                }
            }
            ExportItem::Name { original, exposed } => {
                exports
                    .entry((module, original))
                    .or_default()
                    .push((owner, exposed));
            }
        }
    }
}

fn add_exports<'a>(
    values: &mut HashMap<ValueKey<'a>, Option<usize>>,
    mods: &ModuleTree,
    infos: &'a BTreeMap<String, FileInfo>,
    cancel: &AtomicBool,
) {
    let mut exports = Exports::new();
    for (file, info) in infos {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        for import in &info.imports {
            // Private names are also reachable through super from descendants.
            if import.module_level
                && let Some(owner) = mods.at(file, import.at)
            {
                import.tree.register(mods, owner, owner, &mut exports);
            }
        }
    }
    // Propagate one namespace at a time. A type and a value can be exported
    // under the same name. Each binding can become unique, then ambiguous
    // at most once, so even cyclic re-exports terminate.
    let mut pending: Vec<_> = exports
        .keys()
        .filter(|key| values.contains_key(*key))
        .copied()
        .collect();
    while let Some(key) = pending.pop() {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let Some(aliases) = exports.get(&key) else {
            continue;
        };
        let target = values[&key];
        for &alias in aliases {
            let next = match values.get(&alias) {
                None => target,
                Some(Some(old)) if Some(*old) != target => None,
                _ => continue,
            };
            values.insert(alias, next);
            pending.push(alias);
        }
    }
}

fn module_values<'a>(
    index: &'a super::SymbolIndex,
    mods: &ModuleTree,
) -> HashMap<ValueKey<'a>, Option<usize>> {
    use reviewable_model::model::{KIND_CONST, KIND_FN, KIND_MOD};

    let mut values = HashMap::new();
    for (slot, &(file_id, packed_id)) in index.origin.iter().enumerate() {
        let file = &index.files[crate::idx(file_id)];
        let symbol = &file.model.symbols[crate::idx(packed_id)];
        if file.grammar != "rust"
            || !matches!(symbol.kind, KIND_FN | KIND_CONST)
            || (symbol.parent != NONE
                && file.model.symbols[crate::idx(symbol.parent)].kind != KIND_MOD)
        {
            continue;
        }
        if let Some(module) = mods.at(&file.path, symbol.name_byte) {
            values
                .entry((module, index.symbols[slot].name.as_str()))
                .and_modify(|target| *target = None)
                .or_insert(Some(slot));
        }
    }
    values
}

pub(super) fn associated_owner(index: &super::SymbolIndex, id: usize) -> Option<&str> {
    let (file_id, packed_id) = index.origin[id];
    let file = &index.files[crate::idx(file_id)];
    if file.grammar != "rust" {
        return None;
    }
    let symbol = &file.model.symbols[crate::idx(packed_id)];
    let parent = file.model.symbols.get(crate::idx(symbol.parent))?;
    matches!(
        parent.kind,
        reviewable_model::model::KIND_IMPL | reviewable_model::model::KIND_TRAIT
    )
    .then(|| file.model.strings[crate::idx(parent.name)].as_str())
}

enum ReturnPath {
    Named(RawPath),
    Tuple(Vec<Option<RawPath>>),
}

fn derives_default(item: Node<'_>, src: &str) -> bool {
    let mut prev = item.prev_named_sibling();
    while let Some(node) = prev {
        match node.kind() {
            "attribute_item" => {
                if let Some(attr) = node.named_child(0)
                    && attr
                        .named_child(0)
                        .is_some_and(|n| node_text(src, n) == "derive")
                    && let Some(args) = attr.named_child(1)
                    && args
                        .named_children(&mut args.walk())
                        .any(|n| n.kind() == "identifier" && node_text(src, n) == "Default")
                {
                    return true;
                }
            }
            "line_comment" | "block_comment" => {}
            _ => break,
        }
        prev = node.prev_named_sibling();
    }
    false
}

fn synchronous(node: Node<'_>) -> bool {
    !node.named_children(&mut node.walk()).any(|n| {
        n.kind() == "function_modifiers" && n.children(&mut n.walk()).any(|m| m.kind() == "async")
    })
}

fn return_path(node: Node<'_>, src: &str, file: &str) -> Option<ReturnPath> {
    let ty = node.child_by_field_name("return_type")?;
    if ty.kind() == "tuple_type" && ty.children(&mut ty.walk()).any(|n| n.kind() == ",") {
        let items = ty
            .named_children(&mut ty.walk())
            .filter(|n| !matches!(n.kind(), "line_comment" | "block_comment"))
            .map(|n| scoped_path(n, src, file))
            .collect();
        return Some(ReturnPath::Tuple(items));
    }
    scoped_path(ty, src, file).map(ReturnPath::Named)
}

/// Only use a verified module binding, or a resolved bare call to a function
/// in the very same module. A provisional external namesake is insufficient.
fn factory_sites<'a>(
    index: &'a super::SymbolIndex,
    types: &TypePaths<'_>,
    mods: &ModuleTree,
    infos: &'a BTreeMap<String, FileInfo>,
    module_calls: &[(usize, Option<usize>)],
    cancel: &AtomicBool,
) -> super::rust_types::Results<'a> {
    use super::rust_types::LocalType;
    use reviewable_model::model::{CALL_BARE, CALL_SCOPED};
    let mut results = super::rust_types::Results::default();
    let targets: HashMap<_, _> = module_calls.iter().copied().collect();
    for (slot, call) in index.tree.calls.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if call.value || !matches!(call.form, CALL_BARE | CALL_SCOPED) {
            continue;
        }
        let path = index.tree.paths[crate::idx(call.path_index)].as_str();
        let Some(source) = infos.get(path) else {
            continue;
        };
        let id = match targets.get(&slot) {
            Some(target) => *target,
            None if call.form == CALL_BARE => provisional_target(index, call).filter(|&id| {
                let def = &index.symbols[id];
                let Some(owner) = mods.at(&def.path, index.name_byte(id)) else {
                    return false;
                };
                match source.visible_binding(&call.name, path, call.start, mods) {
                    Some(TypeTarget::Import {
                        module: Some(module),
                        original,
                    }) => *module == owner && original == &def.name,
                    None => mods.at(path, call.start) == Some(owner),
                    _ => false,
                }
            }),
            _ => None,
        };
        let Some(id) = id else { continue };
        let def = &index.symbols[id];
        let Some(info) = infos.get(&def.path) else {
            continue;
        };
        let resolve = |raw: &RawPath| {
            let ty = types.resolve_type(raw, &raw.segments, mods, info)?;
            Some(index.symbols[ty].name.clone())
        };
        let result = match info.returns.get(&index.name_byte(id)) {
            Some(ReturnPath::Named(raw)) => types
                .resolve_type(raw, &raw.segments, mods, info)
                .map(|ty| LocalType::Declared(index.symbols[ty].name.clone(), ty)),
            Some(ReturnPath::Tuple(items)) => Some(LocalType::Tuple(
                items
                    .iter()
                    .map(|item| item.as_ref().and_then(resolve))
                    .collect(),
            )),
            None => types
                .factory_owners
                .get(&id)
                .map(|&ty| LocalType::Declared(index.symbols[ty].name.clone(), ty)),
        };
        if let Some(result) = result {
            results.insert((path, call.start), result);
        }
    }
    // A derive has no indexed function. A declared default method takes
    // precedence and may return a different type.
    for (path, info) in infos {
        for raw in &info.paths {
            if cancel.load(Ordering::Relaxed) {
                return results;
            }
            if let Some((method, prefix)) = raw.segments.split_last()
                && method.name == "default"
                && let Some(ty) = types.resolve_type(raw, prefix, mods, info)
                && !types.uncertain_defaults.contains(&ty)
                && !types.methods.contains_key(&(ty, "default"))
                && !types.members.contains_key(&(ty, "default"))
                && let Some(def) = infos.get(&index.symbols[ty].path)
                && def.derived_defaults.contains(&index.name_byte(ty))
            {
                results.insert(
                    (path.as_str(), method.start),
                    LocalType::Named(index.symbols[ty].name.clone()),
                );
            }
        }
    }
    results
}

fn provisional_target(
    index: &super::SymbolIndex,
    call: &reviewable_model::tree::TreeCall,
) -> Option<usize> {
    if call.target.is_empty() {
        return None;
    }
    index
        .by_name
        .get(&call.name)?
        .iter()
        .copied()
        .find(|&id| super::call_targets_symbol(&call.target, &index.symbols[id]))
}

// Rebind bare Rust calls to free functions and collect paths for the module walk.
fn call_sites<'a>(
    index: &'a super::SymbolIndex,
    mods: &ModuleTree,
    infos: &BTreeMap<String, FileInfo>,
    values: &HashMap<ValueKey<'_>, Option<usize>>,
    bindings: &mut Vec<(usize, Option<usize>)>,
    cancel: &AtomicBool,
) -> HashMap<(&'a str, u32), usize> {
    use reviewable_model::model::{CALL_BARE, CALL_SCOPED};
    let mut sites = HashMap::new();

    for (slot, call) in index.tree.calls.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(path) = index.tree.paths.get(crate::idx(call.path_index)) else {
            continue;
        };
        if !infos.contains_key(path) {
            continue;
        }
        if call.form == CALL_SCOPED {
            sites.insert((path.as_str(), call.start), slot);
        } else if call.form == CALL_BARE
            && !call.value
            && call.target.is_empty()
            && let Some(TypeTarget::Import {
                module: Some(owner),
                original,
            }) = infos[path].visible_binding(&call.name, path, call.start, mods)
            && let Some(&Some(target)) = values.get(&(*owner, original.as_str()))
            && index.symbols[target].is_function()
            && let Some(file) = index.packed(path)
            && let Some(name) = super::packed::string_id(file, &call.name)
            && !infos[path]
                .local_items
                .get(&call.name)
                .is_some_and(|scopes| scopes.iter().any(|scope| scope.contains(&call.start)))
            && !reviewable_model::model::value_hides(file, name, call.start)
        {
            // A file-local tie can be resolved by a named import. Never
            // choose among candidates by display name or cross a local.
            bindings.push((slot, Some(target)));
        } else if call.form == CALL_BARE
            && let Some(id) = provisional_target(index, call)
            && associated_owner(index, id).is_some()
            && let Some(module) = mods.at(path, call.start)
        {
            // Rust requires an explicit receiver or path to call an associated
            // function. A bare helper cannot recurse into an enclosing method.
            let key = match infos[path].visible_binding(&call.name, path, call.start, mods) {
                Some(TypeTarget::AbsoluteImport) => None,
                Some(TypeTarget::Import { module, original }) => {
                    module.map(|m| (m, original.as_str()))
                }
                _ => Some((module, call.name.as_str())),
            };
            let target = key
                .and_then(|key| values.get(&key))
                .copied()
                .flatten()
                .filter(|&id| index.symbols[id].is_function());
            bindings.push((slot, target));
        }
    }
    sites
}

/// A scoped call can appear to be a local call in a single blob. Once
/// the qualifier names a module, only a unique free function there can win.
fn module_calls(
    index: &super::SymbolIndex,
    mods: &ModuleTree,
    infos: &BTreeMap<String, FileInfo>,
    libraries: &LibraryRoots,
    types: &TypePaths<'_>,
    spans: &mut Vec<SpanHit>,
    cancel: &AtomicBool,
) -> Vec<(usize, Option<usize>)> {
    let mut values = module_values(index, mods);
    add_exports(&mut values, mods, infos, cancel);
    let mut bindings = Vec::new();
    let sites = call_sites(index, mods, infos, &values, &mut bindings, cancel);
    for info in infos.values() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        for raw in &info.paths {
            let Some((name, prefix)) = raw.segments.split_last() else {
                continue;
            };
            let Some((first, rest)) = prefix.split_first() else {
                continue;
            };
            let Some(&slot) = sites.get(&(raw.file.as_str(), name.start)) else {
                continue;
            };
            let Some(start) = mods.at(&raw.file, raw.at) else {
                continue;
            };
            let local = step_module(mods, start, first);
            let library = libraries
                .get(&crate_of(mods, start))
                .filter(|(name, _)| matches!(first.kind, SegKind::Name) && first.name == *name)
                .map(|(_, root)| *root);
            // A leading :: selects the extern crate even under a local alias.
            let absolute = raw.at < first.start;
            if absolute && library.is_none() {
                bindings.push((slot, None));
                continue;
            }
            // An explicit import can supply the first module or shadow an
            // outer one, including in a block-local `use ... as ...`.
            let visible = if !absolute && matches!(first.kind, SegKind::Name) {
                info.visible_type(&first.name, raw, mods)
            } else {
                None
            };
            let imported = match visible {
                Some(TypeTarget::Opaque | TypeTarget::AbsoluteImport) => {
                    bindings.push((slot, None));
                    continue;
                }
                Some(TypeTarget::Import {
                    module: Some(owner),
                    original,
                }) => mods[*owner].children.get(original).copied(),
                _ => None,
            };
            // Try the visible type before giving up on a shadowed module.
            // A type parameter or alias cannot justify a same-spelling guess.
            let shadowed = (local.is_some() || library.is_some())
                && !absolute
                && imported.is_none()
                && matches!(first.kind, SegKind::Name)
                && info.bindings.get(&first.name).is_some_and(|bindings| {
                    bindings.iter().any(|binding| {
                        (local.is_none() || binding.shadows_module)
                            && binding.scope.contains(&raw.at)
                            && mods.at(&raw.file, binding.at) == Some(start)
                    })
                });
            let first_module = if shadowed {
                None
            } else if absolute {
                library
            } else {
                imported.or(local).or(library)
            };
            let Some(module) = first_module.and_then(|root| {
                rest.iter()
                    .try_fold(root, |cursor, seg| step_module(mods, cursor, seg))
            }) else {
                let key = types
                    .member_owner(raw, prefix, mods, info)
                    .map(|owner| (owner, name.name.as_str()));
                if key.is_some_and(|key| types.members.contains_key(&key)) {
                    // An imported type can shadow a same-named local method
                    // provisionally chosen for a constant argument.
                    bindings.push((slot, None));
                } else if let Some(target) = key.and_then(|key| types.methods.get(&key)) {
                    bindings.push((slot, *target));
                } else if shadowed || !compatible_owner(index, slot, prefix, mods) {
                    bindings.push((slot, None));
                }
                continue;
            };
            let target = values.get(&(module, name.name.as_str())).copied().flatten();
            // Qualified arguments are provisionally callbacks. A constant
            // gets a reference and a jump, never a caller edge.
            if let Some(target) = target
                && !index.symbols[target].is_function()
            {
                if index.tree.calls[slot].value {
                    spans.push(SpanHit {
                        file: raw.file.clone(),
                        start: name.start,
                        end: name.end,
                        target: SpanTarget::Indexed(target),
                    });
                }
                bindings.push((slot, None));
            } else {
                bindings.push((slot, target));
            }
        }
    }
    bindings
}

// A Rust path that did not walk to a module can still name an associated
// function or a module brought into scope by a glob. A file-level guess
// like Instant::now -> auth::now has neither owner and must be discarded.
fn compatible_owner(
    index: &super::SymbolIndex,
    slot: usize,
    prefix: &[Seg],
    mods: &ModuleTree,
) -> bool {
    let call = &index.tree.calls[slot];
    let Some(owner) = prefix.last() else {
        return false;
    };
    if owner.name == "Self" {
        return true;
    }
    // Even without a provisional edge, a qualified callback can fall
    // through to an unrelated local function during a later click.
    if call.target.is_empty() {
        return !call.value;
    }
    let Some(target) = provisional_target(index, call) else {
        return false;
    };
    let symbol = &index.symbols[target];
    if let Some(ty) = associated_owner(index, target) {
        return super::rust_types::type_key(ty) == owner.name;
    }
    mods.at(&symbol.path, index.name_byte(target))
        .is_some_and(|module| mods[module].target_name == owner.name)
}

fn harvest_queries(index: &super::SymbolIndex, kind: AnalyzerKind) -> Vec<AnalysisQuery> {
    let mut calls = Vec::new();
    let mut names = Vec::new();
    for file in &index.files {
        if AnalyzerKind::for_grammar(&file.grammar) != Some(kind) {
            continue;
        }
        for site in &file.model.sites {
            let Some(name) = file.model.strings.get(crate::idx(site.name)) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let query = AnalysisQuery {
                macro_call: false,
                file: file.path.clone(),
                start: site.start,
                end: site.end,
                name: name.clone(),
            };
            if site.ref_kind == REF_CALL {
                calls.push(query);
            } else if matches!(
                site.ref_kind,
                reviewable_model::model::REF_TYPE
                    | reviewable_model::model::REF_IMPORT
                    | reviewable_model::model::REF_VALUE
                    | reviewable_model::model::REF_READ
                    | reviewable_model::model::REF_WRITE
            ) {
                names.push(query);
            }
        }
    }
    calls.sort_by(|left, right| {
        left.file
            .cmp(&right.file)
            .then_with(|| left.start.cmp(&right.start))
    });
    names.sort_by(|left, right| {
        left.file
            .cmp(&right.file)
            .then_with(|| left.start.cmp(&right.start))
    });
    let mut queries = take_queries_round_robin(calls, PROVIDER_CALL_QUERY_CAP);
    let mut seen: HashSet<(String, u32)> = queries
        .iter()
        .map(|query| (query.file.clone(), query.start))
        .collect();
    let total_cap = queries.len().saturating_add(PROVIDER_QUERY_CAP);
    for query in take_queries_round_robin(names, PROVIDER_QUERY_CAP) {
        push_query_capped(&mut queries, &mut seen, query, total_cap);
    }
    queries
}

/// Take calls from each file in turn so one large file cannot use the whole cap.
fn take_queries_round_robin(queries: Vec<AnalysisQuery>, cap: usize) -> Vec<AnalysisQuery> {
    let mut by_file: BTreeMap<String, Vec<AnalysisQuery>> = BTreeMap::new();
    for query in queries {
        by_file.entry(query.file.clone()).or_default().push(query);
    }
    let mut queues: Vec<std::collections::VecDeque<AnalysisQuery>> =
        by_file.into_values().map(Into::into).collect();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    loop {
        let mut progressed = false;
        for queue in &mut queues {
            let Some(query) = queue.pop_front() else {
                continue;
            };
            progressed = true;
            push_query_capped(&mut out, &mut seen, query, cap);
            if out.len() >= cap {
                return out;
            }
        }
        if !progressed {
            return out;
        }
    }
}

fn empty_built() -> Built {
    Built {
        syntax_calls: Vec::new(),
        syntax_spans: Vec::new(),
        module_calls: Vec::new(),
        symbols: Vec::new(),
        spans: Vec::new(),
        queries: Vec::new(),
        tests: HashMap::new(),
        receiver_bytes: HashMap::new(),
    }
}

fn attach_decls(
    mods: &mut Vec<Mod>,
    parent: usize,
    decls: &[Decl],
    infos: &BTreeMap<String, FileInfo>,
    present: &BTreeSet<String>,
    claimed: &mut HashSet<String>,
) {
    for decl in decls {
        if decl.name.is_empty() || mods[parent].children.contains_key(&decl.name) {
            continue;
        }
        if decl.inline {
            let id = mods.len();
            mods.push(Mod {
                parent: Some(parent),
                children: BTreeMap::new(),
                inline: true,
                target_file: mods[parent].body_file.clone(),
                target_line: decl.name_line,
                target_name: decl.name.clone(),
                body_file: mods[parent].body_file.clone(),
                body_start: decl.body_start,
                body_end: decl.body_end,
                child_dir: join_rel(&mods[parent].child_dir, &decl.name),
            });
            mods[parent].children.insert(decl.name.clone(), id);
            attach_decls(mods, id, &decl.children, infos, present, claimed);
            continue;
        }
        let found = loaded_file(mods, parent, decl, present);
        let Some(found) = found else {
            let id = mods.len();
            mods.push(Mod {
                parent: Some(parent),
                children: BTreeMap::new(),
                inline: false,
                target_file: mods[parent].body_file.clone(),
                target_line: decl.name_line,
                target_name: decl.name.clone(),
                body_file: mods[parent].body_file.clone(),
                body_start: decl.name_start,
                body_end: decl.name_start,
                child_dir: join_rel(&mods[parent].child_dir, &decl.name),
            });
            mods[parent].children.insert(decl.name.clone(), id);
            continue;
        };
        if !claimed.insert(found.clone()) {
            continue;
        }
        let Some(info) = infos.get(&found) else {
            continue;
        };
        let id = mods.len();
        mods.push(Mod {
            parent: Some(parent),
            children: BTreeMap::new(),
            inline: false,
            target_file: found.clone(),
            target_line: 1,
            target_name: decl.name.clone(),
            body_file: found.clone(),
            body_start: 0,
            body_end: info.source_len,
            child_dir: child_dir(&found, ModuleFileKind::Submodule),
        });
        mods[parent].children.insert(decl.name.clone(), id);
        attach_decls(mods, id, &info.mods, infos, present, claimed);
    }
}

/// `#[path]` is relative to the file that contains the attribute, except inside
/// an inline module, where it is relative to that module's directory.
fn loaded_file(
    mods: &[Mod],
    parent: usize,
    decl: &Decl,
    present: &BTreeSet<String>,
) -> Option<String> {
    let module = &mods[parent];
    if let Some(rel) = &decl.path_attr {
        let base = if module.inline {
            module.child_dir.clone()
        } else {
            parent_dir(&module.body_file)
        };
        let file = normalize_rel(&join_rel(&base, rel));
        return present.contains(&file).then_some(file);
    }
    let rs = join_rel(&module.child_dir, &format!("{}.rs", decl.name));
    if present.contains(&rs) {
        return Some(rs);
    }
    let mod_rs = join_rel(&join_rel(&module.child_dir, &decl.name), "mod.rs");
    present.contains(&mod_rs).then_some(mod_rs)
}

fn extract_mods(node: Node<'_>, src: &str) -> Vec<Decl> {
    let mut out = Vec::new();
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if child.kind() == "mod_item" {
            out.push(decl_from(child, src));
        }
    }
    out
}

fn node_start(node: Node<'_>) -> u32 {
    u32::try_from(node.start_byte()).unwrap_or(u32::MAX)
}

fn node_end(node: Node<'_>) -> u32 {
    u32::try_from(node.end_byte()).unwrap_or(u32::MAX)
}

fn decl_from(item: Node<'_>, src: &str) -> Decl {
    let name_node = item.child_by_field_name("name");
    let name = name_node
        .map(|node| node_text(src, node).to_owned())
        .unwrap_or_default();
    let name_start = name_node.map_or(0, node_start);
    let name_line = line_of(src, name_start);
    let body = item.child_by_field_name("body");
    let inline = body.is_some();
    let children = body.map(|node| extract_mods(node, src)).unwrap_or_default();
    Decl {
        name,
        name_start,
        name_line,
        path_attr: path_attribute(item, src),
        inline,
        body_start: body.map_or(0, node_start),
        body_end: body.map_or(0, node_end),
        children,
    }
}

fn type_binding(node: Node<'_>, src: &str) -> Option<(String, TypeBinding)> {
    if !matches!(
        node.kind(),
        "enum_item"
            | "struct_item"
            | "union_item"
            | "type_item"
            | "mod_item"
            | "trait_item"
            | "type_parameter"
    ) {
        return None;
    }
    let name = node.child_by_field_name("name")?;
    let mut parent = node.parent()?;
    if node.kind() == "type_parameter" {
        parent = parent.parent()?;
    }
    Some((
        node_text(src, name).to_owned(),
        TypeBinding {
            shadows_module: parent.kind() == "block" || node.kind() == "type_parameter",
            at: node_start(node),
            scope: node_start(parent)..node_end(parent),
            target: if matches!(node.kind(), "type_item" | "type_parameter") {
                TypeTarget::Opaque
            } else {
                TypeTarget::Declaration(node_start(name))
            },
        },
    ))
}

fn module_item(mut node: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "source_file" => return true,
            "declaration_list" | "mod_item" => node = parent,
            _ => return false,
        }
    }
    false
}

fn named_export(node: Node<'_>, src: &str, parent: ImportRoot) -> Option<Export> {
    let root = if node_text(src, node).starts_with("::") {
        ImportRoot::Absolute
    } else {
        parent
    };
    if matches!(node.kind(), "scoped_use_list" | "use_list") {
        let (prefix, list) = if node.kind() == "use_list" {
            (Vec::new(), node)
        } else {
            (
                segments_of(node.child_by_field_name("path")?, src)?,
                node.child_by_field_name("list")?,
            )
        };
        let mut cursor = list.walk();
        let children = list
            .named_children(&mut cursor)
            .filter_map(|child| named_export(child, src, root))
            .collect();
        return Some(Export {
            root,
            prefix,
            item: ExportItem::Group(children),
        });
    }
    let alias = node.child_by_field_name("alias");
    let path = if alias.is_some() {
        node.child_by_field_name("path")?
    } else {
        node
    };
    if path.kind() == "self" {
        let alias = alias.map(|name| node_text(src, name).to_owned());
        return (alias.as_deref() != Some("_")).then_some(Export {
            root,
            prefix: Vec::new(),
            item: ExportItem::SelfImport(alias),
        });
    }
    let mut prefix = segments_of(path, src)?;
    let original = prefix.pop()?;
    if !matches!(original.kind, SegKind::Name) {
        return None;
    }
    let exposed = alias.map_or_else(
        || original.name.clone(),
        |name| node_text(src, name).to_owned(),
    );
    (exposed != "_").then_some(Export {
        root,
        prefix,
        item: ExportItem::Name {
            original: original.name,
            exposed,
        },
    })
}

fn enclosing_impl(item: Node<'_>) -> Option<Node<'_>> {
    item.parent()?.parent().filter(|n| n.kind() == "impl_item")
}

fn harvest_result(node: Node<'_>, src: &str, file: &str, info: &mut FileInfo) {
    let Some(name) = node.child_by_field_name("name") else {
        return;
    };
    let owner = enclosing_impl(node);
    let trait_name = owner
        .and_then(|n| n.child_by_field_name("trait"))
        .map(|n| node_text(src, n));
    if trait_name.is_some()
        && !(node_text(src, name) == "default"
            && matches!(
                trait_name,
                Some("Default" | "std::default::Default" | "core::default::Default")
            ))
    {
        return;
    }
    // Even a non-function or an async method can hide a derived default.
    if let Some(ty) = owner.and_then(|n| n.child_by_field_name("type"))
        && let Some(raw) = nominal_type_path(ty, src, file)
    {
        info.impl_owners.insert(node_start(name), raw);
    }
    if has_self_parameter(node) {
        info.receiver_methods.insert(node_start(name));
    }
    if node.kind() != "function_item" || !synchronous(node) {
        return;
    }
    if owner.is_some()
        && node
            .child_by_field_name("return_type")
            .is_some_and(|ty| node_text(src, ty) == "Self")
    {
        info.self_factories.insert(node_start(name));
    } else if (module_item(node) || owner.is_some())
        && let Some(result) = return_path(node, src, file)
    {
        info.returns.insert(node_start(name), result);
    }
}

/// Resolve type annotations in the module that contains the annotation.
pub(super) struct ReceiverContext<'a> {
    pub(super) paths: &'a TypePaths<'a>,
    mods: &'a ModuleTree,
    infos: &'a BTreeMap<String, FileInfo>,
}

impl ReceiverContext<'_> {
    pub(super) fn receiverless(&self, index: &super::SymbolIndex, method: usize) -> bool {
        let byte = index.name_byte(method);
        self.infos
            .get(&index.symbols[method].path)
            .is_some_and(|info| {
                info.impl_owners.contains_key(&byte) && !info.receiver_methods.contains(&byte)
            })
    }

    /// Follow a method only when its impl and result both have verified
    /// declarations. Arbitrary adapters and trait dispatch stay with the LSP.
    pub(super) fn method_result(
        &self,
        index: &super::SymbolIndex,
        owner: usize,
        name: &str,
    ) -> Option<usize> {
        let method = self.paths.method(owner, name)?;
        let info = self.infos.get(&index.symbols[method].path)?;
        if !info.receiver_methods.contains(&index.name_byte(method)) {
            return None;
        }
        if let Some(id) = self.paths.factory_owners.get(&method) {
            return Some(*id);
        }
        let ReturnPath::Named(raw) = info.returns.get(&index.name_byte(method))? else {
            return None;
        };
        self.paths.resolve_type(raw, &raw.segments, self.mods, info)
    }

    pub(super) fn declaration(&self, node: Node<'_>, src: &str, file: &str) -> Option<usize> {
        let mut ty = node;
        if node_text(src, node) == "Self" {
            ty = enclosing_impl_type(node)?;
        }
        let raw = nominal_type_path(ty, src, file)?;
        self.paths
            .resolve_type(&raw, &raw.segments, self.mods, self.infos.get(file)?)
    }

    pub(super) fn standard_wrapper(&self, name: &str, node: Node<'_>, file: &str) -> bool {
        if self.unshadowed(name, node, file) {
            return true;
        }
        let Some(info) = self.infos.get(file) else {
            return false;
        };
        let Some(binding) = info.nearest_binding(name, file, node_start(node), self.mods) else {
            return false;
        };
        // An explicit standard import is equivalent to the prelude. Leave
        // aliases and grouped re-exports to semantic resolution.
        info.imports.iter().any(|import| {
            import.at == binding.at
                && matches!(&import.tree.item, ExportItem::Name { original, .. } if original == name)
                && matches!(import.tree.prefix.as_slice(), [root, module]
                    if matches!(root.name.as_str(), "std" | "core") && matches!((module.name.as_str(), name), ("option", "Option") | ("result", "Result")))
        })
    }

    pub(super) fn unshadowed(&self, name: &str, node: Node<'_>, file: &str) -> bool {
        self.infos.get(file).is_some_and(|info| {
            !info.bindings.get(name).is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item.scope.contains(&node_start(node)))
            })
        })
    }
}

struct FieldPath {
    ty: RawPath,
    optional: bool,
    bare_option: bool,
}

// Both impl<T> Wrap<T> and Wrap::<u8>::LIMIT name the declaration of Wrap.
fn type_head(node: Node<'_>) -> Option<Node<'_>> {
    if node.kind() == "generic_type" {
        node.child_by_field_name("type")
    } else {
        Some(node)
    }
}

fn enclosing_impl_type(mut node: Node<'_>) -> Option<Node<'_>> {
    loop {
        node = node.parent()?;
        match node.kind() {
            "impl_item" => return node.child_by_field_name("type"),
            "trait_item" => return None,
            _ => {}
        }
    }
}

fn field_path(node: Node<'_>, src: &str, file: &str) -> Option<FieldPath> {
    let mut ty = node.child_by_field_name("type")?;
    let optional = ty.kind() == "generic_type"
        && matches!(
            node_text(src, ty.child_by_field_name("type")?),
            "Option" | "std::option::Option" | "core::option::Option"
        );
    let bare_option = optional && node_text(src, ty.child_by_field_name("type")?) == "Option";
    if optional {
        let args = ty.child_by_field_name("type_arguments")?;
        ty = args.named_child(0)?;
    }
    Some(FieldPath {
        ty: scoped_path(ty, src, file)?,
        optional,
        bare_option,
    })
}

fn harvest_paths(node: Node<'_>, src: &str, file: &str, info: &mut FileInfo) {
    if node.kind() == "visibility_modifier"
        && let Some(raw) = visibility_path(node, src, file)
    {
        info.paths.push(raw);
    }
    if matches!(node.kind(), "scoped_identifier" | "scoped_type_identifier")
        && !inside_visibility(node)
        && !matches!(
            node.parent().map(|parent| parent.kind()),
            Some("scoped_identifier" | "scoped_type_identifier")
        )
        && let Some(raw) = scoped_path(node, src, file)
    {
        if raw.segments.len() == 2
            && raw.segments[0].name == "Self"
            && let Some(ty) = enclosing_impl_type(node)
            && let Some(owner) = nominal_type_path(ty, src, file)
        {
            info.self_owners.insert(raw.at, owner);
        }
        info.paths.push(raw);
    }
}

fn has_self_parameter(node: Node<'_>) -> bool {
    node.child_by_field_name("parameters")
        .is_some_and(|params| {
            params.named_children(&mut params.walk()).any(|p| {
                p.kind() == "self_parameter"
                    || p.child_by_field_name("pattern")
                        .is_some_and(|pat| pat.kind() == "self")
            })
        })
}

fn nominal_type_path(ty: Node<'_>, src: &str, file: &str) -> Option<RawPath> {
    scoped_path(type_head(ty)?, src, file)
}

fn harvest_fields(
    node: Node<'_>,
    src: &str,
    file: &str,
    info: &mut FileInfo,
    self_fields: &mut Vec<Seg>,
) {
    if node.kind() == "field_declaration"
        && let Some(name) = node.child_by_field_name("name")
        && let Some(path) = field_path(node, src, file)
    {
        info.field_types.insert(node_start(name), path);
    }
    if node.kind() == "parameter"
        && let Some(name) = node.child_by_field_name("pattern")
        && name.kind() == "identifier"
        && let Some(mut ty) = node.child_by_field_name("type")
    {
        while ty.kind() == "reference_type"
            && let Some(inner) = ty.child_by_field_name("type")
        {
            ty = inner;
        }
        if let Some(path) = scoped_path(ty, src, file) {
            info.parameters.insert(node_start(name), path);
        }
    }
    if node.kind() == "field_expression"
        && let Some(receiver) = node.child_by_field_name("value")
        && matches!(receiver.kind(), "identifier" | "self")
        && let Some(field) = node.child_by_field_name("field")
        && field.kind() == "field_identifier"
    {
        let segment = Seg {
            kind: SegKind::Name,
            start: node_start(field),
            end: node_end(field),
            name: node_text(src, field).to_owned(),
        };
        if receiver.kind() == "self" {
            self_fields.push(segment);
        } else {
            info.fields.insert(node_start(receiver), segment);
        }
    }
}

fn harvest(node: Node<'_>, src: &str, file: &str, info: &mut FileInfo, self_fields: &mut Vec<Seg>) {
    harvest_fields(node, src, file, info, self_fields);
    // Block items are visible even before their declaration. Their packed
    // span covers the declaration alone, unlike a let binding's scope.
    if matches!(node.kind(), "const_item" | "static_item" | "function_item")
        && let Some(block) = node.parent()
        && block.kind() == "block"
        && let Some(name) = node.child_by_field_name("name")
    {
        info.local_items
            .entry(node_text(src, name).to_owned())
            .or_default()
            .push(node_start(block)..node_end(block));
    }
    if let Some((name, binding)) = type_binding(node, src) {
        info.bindings.entry(name).or_default().push(binding);
    }
    if matches!(node.kind(), "struct_item" | "enum_item")
        && let Some(name) = node.child_by_field_name("name")
        && derives_default(node, src)
    {
        info.derived_defaults.insert(node_start(name));
    }
    // Incomplete impls may hide a default override from the grammar.
    if node.kind() == "impl_item"
        && node.has_error()
        && let Some(ty) = node.child_by_field_name("type")
        && let Some(raw) = scoped_path(ty, src, file)
    {
        info.uncertain_defaults.push(raw);
    }
    if matches!(node.kind(), "function_item" | "const_item") {
        harvest_result(node, src, file, info);
    }
    if matches!(node.kind(), "function_item" | "function_signature_item")
        && has_test_attribute(node, src)
        && let Some(name) = node.child_by_field_name("name")
    {
        info.tests.push(node_start(name));
    }
    harvest_paths(node, src, file, info);
    if node.kind() == "use_declaration" {
        collect_use_idents(node, src, file, &mut info.uses);
        if let Some(parent) = node.parent()
            && let Some(arg) = node.child_by_field_name("argument")
            && let Some(tree) = named_export(arg, src, ImportRoot::Relative)
        {
            info.imports.push(Import {
                at: node_start(node),
                scope: node_start(parent)..node_end(parent),
                module_level: module_item(node),
                tree,
            });
        }
    }
    // The walk visits names in byte order. Module keywords keep their own resolution.
    if node.kind() == "self"
        && !matches!(
            node.parent().map(|parent| parent.kind()),
            Some(
                "scoped_identifier"
                    | "scoped_type_identifier"
                    | "visibility_modifier"
                    | "use_declaration"
                    | "use_list"
                    | "scoped_use_list"
                    | "use_as_clause"
                    | "token_tree_pattern"
                    | "token_repetition_pattern"
            )
        )
    {
        info.receiver_bytes.push(node_start(node));
    }
    if node.kind() == "identifier" && macro_call_candidate(node) {
        info.macro_calls.push(node_start(node));
    }
    if node.kind() == "field_identifier"
        && let Some(parent) = node.parent()
        && parent.kind() == "field_expression"
        && parent.child_by_field_name("field") == Some(node)
        && let Some(call) = parent.parent()
        && call.kind() == "call_expression"
        && call.child_by_field_name("function") == Some(parent)
    {
        let name = node_text(src, node);
        if !name.is_empty() {
            info.methods.push(AnalysisQuery {
                macro_call: false,
                file: file.to_owned(),
                start: node_start(node),
                end: node_end(node),
                name: name.to_owned(),
            });
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        // Closures capture self, but nested functions start a new receiver scope.
        if child.kind() == "function_item" {
            let mut fields = Vec::new();
            harvest(child, src, file, info, &mut fields);
            if !fields.is_empty()
                && has_self_parameter(child)
                && let Some(ty) =
                    enclosing_impl(child).and_then(|item| item.child_by_field_name("type"))
                && let Some(owner) = nominal_type_path(ty, src, file)
            {
                info.self_fields.push((owner, fields));
            }
        } else {
            harvest(child, src, file, info, self_fields);
        }
    }
}

// Token trees also occur in attributes and macro definitions. Only consider
// an identifier followed by a parenthesized group inside an invocation.
// rust-analyzer includes plain function values among incoming references.
fn macro_call_candidate(node: Node<'_>) -> bool {
    let Some(mut parent) = node.parent().filter(|p| p.kind() == "token_tree") else {
        return false;
    };
    let Some(group) = argument_group(node) else {
        return false;
    };
    if group.kind() != "token_tree" || group.child(0).is_none_or(|c| c.kind() != "(") {
        return false;
    }
    while let Some(outer) = parent.parent() {
        if outer.kind() != "token_tree" {
            return outer.kind() == "macro_invocation";
        }
        parent = outer;
    }
    false
}

fn next_token(node: Node<'_>) -> Option<Node<'_>> {
    let mut next = node.next_sibling()?;
    while next.is_extra() {
        next = next.next_sibling()?;
    }
    Some(next)
}

// Skip a turbofish, including nested types such as check::<Vec<u8>>().
// Limit speculative lookahead on malformed or non-Rust macro input.
fn argument_group(node: Node<'_>) -> Option<Node<'_>> {
    let mut token = next_token(node)?;
    if token.kind() != "::" {
        return Some(token);
    }
    token = next_token(token)?;
    if token.kind() != "<" {
        return None;
    }
    let mut depth = 1u32;
    for _ in 0..64 {
        token = next_token(token)?;
        match token.kind() {
            "<" => depth += 1,
            ">" => depth -= 1,
            ">>" => depth = depth.checked_sub(2)?,
            _ => {}
        }
        if depth == 0 {
            return next_token(token);
        }
    }
    None
}

fn has_in_token(node: Node<'_>) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor).any(|child| child.kind() == "in")
}

fn inside_visibility(node: Node<'_>) -> bool {
    let mut parent = node.parent();
    while let Some(current) = parent {
        if current.kind() == "visibility_modifier" {
            return true;
        }
        parent = current.parent();
    }
    false
}

/// `pub(crate)`, `pub(self)`, and `pub(super)` are visibility, not a path.
/// `pub(in crate::ui)` is a path. The `in` token is what separates them.
fn visibility_path(node: Node<'_>, src: &str, file: &str) -> Option<RawPath> {
    if !has_in_token(node) {
        return None;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if let Some(segments) = segments_of(child, src)
            && segments
                .first()
                .is_some_and(|seg| !matches!(seg.kind, SegKind::Name))
        {
            return Some(RawPath {
                file: file.to_owned(),
                at: node_start(child),
                segments,
            });
        }
    }
    None
}

fn scoped_path(node: Node<'_>, src: &str, file: &str) -> Option<RawPath> {
    let segments = segments_of(node, src)?;
    Some(RawPath {
        file: file.to_owned(),
        at: node_start(node),
        segments,
    })
}

fn segments_of(node: Node<'_>, src: &str) -> Option<Vec<Seg>> {
    match node.kind() {
        "crate" => Some(vec![keyword_seg(SegKind::Crate, node)]),
        "self" => Some(vec![keyword_seg(SegKind::SelfKw, node)]),
        "super" => Some(vec![keyword_seg(SegKind::Super, node)]),
        "identifier" | "type_identifier" => {
            let name = node_text(src, node).to_owned();
            if name.is_empty() {
                None
            } else {
                Some(vec![Seg {
                    kind: SegKind::Name,
                    start: node_start(node),
                    end: node_end(node),
                    name,
                }])
            }
        }
        "scoped_identifier" | "scoped_type_identifier" => {
            let mut out = Vec::new();
            if let Some(path) = node.child_by_field_name("path") {
                out.extend(segments_of(type_head(path)?, src)?);
            }
            let name = node.child_by_field_name("name")?;
            out.extend(segments_of(name, src)?);
            if out.is_empty() { None } else { Some(out) }
        }
        _ => None,
    }
}

fn keyword_seg(kind: SegKind, node: Node<'_>) -> Seg {
    let name = match kind {
        SegKind::Crate => "crate",
        SegKind::SelfKw => "self",
        SegKind::Super => "super",
        SegKind::Name => "",
    };
    Seg {
        kind,
        start: node_start(node),
        end: node_end(node),
        name: name.to_owned(),
    }
}

fn collect_use_idents(node: Node<'_>, src: &str, file: &str, out: &mut Vec<AnalysisQuery>) {
    if node.kind() == "identifier" || node.kind() == "type_identifier" {
        let name = node_text(src, node);
        if !name.is_empty() {
            out.push(AnalysisQuery {
                macro_call: false,
                file: file.to_owned(),
                start: node_start(node),
                end: node_end(node),
                name: name.to_owned(),
            });
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_use_idents(child, src, file, out);
    }
}

/// Tree-sitter parses the qualifier in `OpenKind::Reconcile` as a value
/// identifier. Its type role depends on this snapshot's module tree and
/// enum definitions. Field accesses on typed parameters also need the module
/// tree to identify their struct. Keep both links out of the blob cache.
#[derive(Default)]
pub(super) struct TypePaths<'a> {
    receiver_fields: HashMap<(&'a str, &'a str), (usize, bool)>,
    definitions: HashMap<(&'a str, Option<usize>, &'a str), Option<usize>>,
    fields: HashMap<(usize, &'a str), Option<usize>>,
    // Enum variants and inherent constants share the type-qualified value namespace.
    members: HashMap<(usize, &'a str), Option<usize>>,
    methods: HashMap<(usize, &'a str), Option<usize>>,
    uncertain_defaults: HashSet<usize>,
    method_owners: HashMap<usize, usize>,
    factory_owners: HashMap<usize, usize>,
    declarations: HashMap<(&'a str, u32), usize>,
    names: HashSet<&'a str>,
}

impl<'a> TypePaths<'a> {
    pub(super) fn receiver_field(&self, owner: &str, field: &str) -> Option<(usize, bool)> {
        self.receiver_fields.get(&(owner, field)).copied()
    }

    pub(super) fn compatible_method(&self, ty: usize, target: usize) -> bool {
        self.method_owners
            .get(&target)
            .is_none_or(|owner| *owner == ty)
    }

    pub(super) fn method(&self, ty: usize, method: &str) -> Option<usize> {
        self.methods.get(&(ty, method)).copied().flatten()
    }

    fn collect_receiver_fields(
        &mut self,
        index: &'a super::SymbolIndex,
        mods: &ModuleTree,
        infos: &BTreeMap<String, FileInfo>,
    ) {
        for (&(owner, field), &target) in &self.fields {
            let Some(target) = target else { continue };
            let Some(info) = infos.get(&index.symbols[target].path) else {
                continue;
            };
            let Some(path) = info.field_types.get(&index.name_byte(target)) else {
                continue;
            };
            let raw = &path.ty;
            if path.bare_option && info.visible_type("Option", raw, mods).is_some() {
                continue;
            }
            if let Some(ty) = self.resolve_type(raw, &raw.segments, mods, info) {
                self.receiver_fields
                    .insert((&index.symbols[owner].name, field), (ty, path.optional));
            }
        }
    }

    fn new(
        index: &'a super::SymbolIndex,
        mods: &'a ModuleTree,
        infos: &'a BTreeMap<String, FileInfo>,
        cancel: &AtomicBool,
    ) -> Self {
        use reviewable_model::model::KIND_ENUM;
        use reviewable_model::model::KIND_FIELD;
        use reviewable_model::model::KIND_MOD;
        use reviewable_model::model::KIND_STRUCT;
        use reviewable_model::model::ROLE_VARIANT;

        let mut paths = Self::default();
        for (slot, &(file_id, packed_id)) in index.origin.iter().enumerate() {
            let file = &index.files[crate::idx(file_id)];
            if file.grammar != "rust" {
                continue;
            }
            let symbol = &file.model.symbols[crate::idx(packed_id)];
            let name = index.symbols[slot].name.as_str();
            if matches!(symbol.kind, KIND_ENUM | KIND_STRUCT) {
                paths
                    .declarations
                    .insert((&file.path, symbol.name_byte), slot);
                if symbol.parent != NONE
                    && file.model.symbols[crate::idx(symbol.parent)].kind != KIND_MOD
                {
                    continue;
                }
                let module = mods.at(&file.path, symbol.name_byte);
                paths.names.insert(name);
                paths
                    .definitions
                    .entry((&file.path, module, name))
                    .and_modify(|target| *target = None)
                    .or_insert(Some(slot));
            } else if symbol.kind == KIND_FIELD
                && let Some(parent) = index.symbol_position(file_id, symbol.parent)
            {
                let members = if symbol.role == ROLE_VARIANT {
                    &mut paths.members
                } else {
                    &mut paths.fields
                };
                members
                    .entry((parent, name))
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(slot));
            }
        }
        // A path like super::Name::VALUE can reach a named import in the
        // parent module. Keep type exports separate from free functions.
        let mut types = paths
            .definitions
            .iter()
            .filter_map(|(&(_, module, name), &target)| Some(((module?, name), target)))
            .collect();
        add_exports(&mut types, mods, infos, cancel);
        for ((module, name), target) in types {
            paths.names.insert(name);
            paths
                .definitions
                .insert((&mods[module].body_file, Some(module), name), target);
        }
        paths.collect_receiver_fields(index, mods, infos);
        // An inherent impl can precede its declaration. Retain ambiguity
        // across impls and resolve explicit factory owners like super::App
        // against the module where the impl was written.
        for (slot, symbol) in index.symbols.iter().enumerate() {
            let Some(info) = infos.get(&symbol.path) else {
                continue;
            };
            let at = index.name_byte(slot);
            let raw = info.impl_owners.get(&at);
            if symbol.kind == "const"
                && let Some(raw) = raw
                && let Some(ty) = paths.resolve_type(raw, &raw.segments, mods, info)
            {
                paths
                    .members
                    .entry((ty, &symbol.name))
                    .and_modify(|target| *target = None)
                    .or_insert(Some(slot));
            }
            if !symbol.is_function() {
                continue;
            }
            let Some(owner) = associated_owner(index, slot) else {
                continue;
            };
            let module = mods.at(&symbol.path, at);
            let ty = if let Some(raw) = raw {
                paths.resolve_type(raw, &raw.segments, mods, info)
            } else {
                paths
                    .definitions
                    .get(&(symbol.path.as_str(), module, owner))
                    .copied()
                    .flatten()
            };
            if let Some(ty) = ty {
                paths.method_owners.insert(slot, ty);
                if info.self_factories.contains(&at) {
                    paths.factory_owners.insert(slot, ty);
                }
                paths
                    .methods
                    .entry((ty, &symbol.name))
                    .and_modify(|target| *target = None)
                    .or_insert(Some(slot));
            }
        }
        for info in infos.values() {
            for raw in &info.uncertain_defaults {
                if let Some(ty) = paths.resolve_type(raw, &raw.segments, mods, info) {
                    paths.uncertain_defaults.insert(ty);
                }
            }
        }
        paths
    }

    // Resolve self through its impl. For named receivers follow the packed binding
    // because a later let or closure parameter can shadow a typed parameter.
    fn link_fields(
        &self,
        model: &reviewable_model::PackedFile,
        info: &FileInfo,
        mods: &ModuleTree,
        spans: &mut Vec<SpanHit>,
    ) {
        if info.fields.is_empty() && info.self_fields.is_empty() {
            return;
        }
        // Only packed field accesses qualify. A method can share a field's name.
        let field_bytes: HashSet<_> = model.field_spans.iter().map(|&(start, _)| start).collect();
        let mut link = |owner, field: &Seg, file: &str| {
            if let Some(&Some(index)) = self.fields.get(&(owner, field.name.as_str())) {
                spans.push(SpanHit {
                    file: file.to_owned(),
                    start: field.start,
                    end: field.end,
                    target: SpanTarget::Indexed(index),
                });
            }
        };
        for (ty, fields) in &info.self_fields {
            if let Some(owner) = self.resolve_type(ty, &ty.segments, mods, info) {
                for field in fields {
                    if field_bytes.contains(&field.start) {
                        link(owner, field, &ty.file);
                    }
                }
            }
        }
        if info.fields.is_empty() || info.parameters.is_empty() {
            return;
        }
        for site in &model.sites {
            if let Some(field) = info.fields.get(&site.start)
                && field_bytes.contains(&field.start)
                && let Some(binding) = model.symbols.get(crate::idx(site.target))
                && (binding.scope_start..binding.scope_end).contains(&site.start)
                && let Some(ty) = info.parameters.get(&binding.name_byte)
                && let Some(owner) = self.resolve_type(ty, &ty.segments, mods, info)
            {
                link(owner, field, &ty.file);
            }
        }
    }

    fn resolve_type(
        &self,
        raw: &RawPath,
        segments: &[Seg],
        mods: &ModuleTree,
        info: &FileInfo,
    ) -> Option<usize> {
        // Absolute paths bypass local aliases, including in variant and field lookups.
        if raw.at < segments.first()?.start {
            return None;
        }
        let (qualifier, prefix) = segments.split_last()?;
        let target = if prefix.is_empty() {
            match info.visible_type(&qualifier.name, raw, mods)? {
                TypeTarget::Opaque | TypeTarget::AbsoluteImport => return None,
                TypeTarget::Declaration(byte) => {
                    *self.declarations.get(&(raw.file.as_str(), *byte))?
                }
                TypeTarget::Import { module, original } => {
                    self.definition((*module)?, &[], original, mods)?
                }
            }
        } else {
            if !self.names.contains(qualifier.name.as_str()) {
                return None;
            }
            let module = mods.at(&raw.file, raw.at)?;
            // A block-local alias may hide a child module with the same name.
            let first = &prefix[0];
            if matches!(first.kind, SegKind::Name)
                && let TypeTarget::Import {
                    module: owner,
                    original,
                } = info.visible_type(&first.name, raw, mods)?
            {
                let imported = *mods[(*owner)?].children.get(original)?;
                self.definition(imported, &prefix[1..], &qualifier.name, mods)?
            } else {
                self.definition(module, prefix, &qualifier.name, mods)?
            }
        };
        Some(target)
    }

    fn member_owner(
        &self,
        raw: &RawPath,
        prefix: &[Seg],
        mods: &ModuleTree,
        info: &FileInfo,
    ) -> Option<usize> {
        if let Some(owner) = info.self_owners.get(&raw.at) {
            self.resolve_type(owner, &owner.segments, mods, info)
        } else {
            self.resolve_type(raw, prefix, mods, info)
        }
    }

    fn resolve_member(
        &self,
        raw: &RawPath,
        mods: &ModuleTree,
        info: &FileInfo,
    ) -> Option<[SpanHit; 2]> {
        let (member, ty) = raw.segments.split_last()?;
        let qualifier = ty.last()?;
        let target = self.member_owner(raw, ty, mods, info)?;
        // Qualified arguments start as possible callbacks. Bind the value
        // itself so References can record a read without a call edge.
        let key = (target, member.name.as_str());
        let member_target = (*self.members.get(&key)?)?;
        // Distinct generic specializations can define a method and a
        // constant with this name. Syntax alone cannot choose between them.
        if self.methods.contains_key(&key) {
            return None;
        }
        Some(
            [(qualifier, target), (member, member_target)].map(|(segment, index)| SpanHit {
                file: raw.file.clone(),
                start: segment.start,
                end: segment.end,
                target: SpanTarget::Indexed(index),
            }),
        )
    }

    fn definition(
        &self,
        mut module: usize,
        prefix: &[Seg],
        name: &str,
        mods: &ModuleTree,
    ) -> Option<usize> {
        for seg in prefix {
            module = step_module(mods, module, seg)?;
        }
        self.definitions
            .get(&(mods[module].body_file.as_str(), Some(module), name))
            .copied()
            .flatten()
    }
}

fn step_module(mods: &ModuleTree, cursor: usize, seg: &Seg) -> Option<usize> {
    match seg.kind {
        SegKind::Crate => Some(crate_of(mods, cursor)),
        SegKind::SelfKw => Some(cursor),
        SegKind::Super => mods[cursor].parent,
        SegKind::Name => mods[cursor].children.get(&seg.name).copied(),
    }
}

fn resolve_path(
    raw: &RawPath,
    mods: &ModuleTree,
    symbols: &mut Vec<Symbol>,
    spans: &mut Vec<SpanHit>,
    queries: &mut Vec<AnalysisQuery>,
    seen: &mut HashSet<(String, u32)>,
) {
    let Some(mut cursor) = mods.at(&raw.file, raw.at) else {
        queue_unresolved(raw, 0, queries, seen);
        return;
    };
    for (index, seg) in raw.segments.iter().enumerate() {
        let next = step_module(mods, cursor, seg);
        let Some(next) = next else {
            queue_unresolved(raw, index, queries, seen);
            break;
        };
        cursor = next;
        let symbol = symbol_for(symbols, &mods[cursor]);
        spans.push(SpanHit {
            file: raw.file.clone(),
            start: seg.start,
            end: seg.end,
            target: SpanTarget::Module(symbol),
        });
    }
}

fn queue_unresolved(
    raw: &RawPath,
    from: usize,
    queries: &mut Vec<AnalysisQuery>,
    seen: &mut HashSet<(String, u32)>,
) {
    let Some(seg) = raw.segments.get(from) else {
        return;
    };
    if matches!(seg.kind, SegKind::Name) {
        push_query(
            queries,
            seen,
            AnalysisQuery {
                macro_call: false,
                file: raw.file.clone(),
                start: seg.start,
                end: seg.end,
                name: seg.name.clone(),
            },
        );
    }
}

// The module walk repeatedly asks which inline module encloses a name.
// Search only spans in that file, keeping declaration order on equal widths.
struct ModuleTree {
    entries: Vec<Mod>,
    by_file: HashMap<String, SpanIndex<usize>>,
}

impl ModuleTree {
    fn new(entries: Vec<Mod>) -> Self {
        let mut files = HashMap::new();
        for (id, module) in entries.iter().enumerate() {
            files
                .entry(module.body_file.as_str())
                .or_insert_with(Vec::new)
                .push((module.body_start, module.body_end, id));
        }
        let by_file = files
            .into_iter()
            .map(|(path, spans)| (path.to_owned(), SpanIndex::new(spans.into_iter())))
            .collect();
        Self { entries, by_file }
    }

    fn at(&self, file: &str, byte: u32) -> Option<usize> {
        self.by_file.get(file)?.tightest(byte)
    }
}

impl std::ops::Index<usize> for ModuleTree {
    type Output = Mod;
    fn index(&self, id: usize) -> &Mod {
        &self.entries[id]
    }
}

fn crate_of(mods: &ModuleTree, mut index: usize) -> usize {
    while let Some(parent) = mods[index].parent {
        index = parent;
    }
    index
}

fn symbol_for(symbols: &mut Vec<Symbol>, module: &Mod) -> usize {
    if let Some(index) = symbols.iter().position(|symbol| {
        symbol.path == module.target_file
            && symbol.start_line == module.target_line
            && symbol.name == module.target_name
    }) {
        return index;
    }
    let index = symbols.len();
    symbols.push(module_symbol(
        &module.target_name,
        &module.target_file,
        module.target_line,
    ));
    index
}

fn push_query_capped(
    queries: &mut Vec<AnalysisQuery>,
    seen: &mut HashSet<(String, u32)>,
    query: AnalysisQuery,
    cap: usize,
) {
    if queries.len() >= cap {
        return;
    }
    push_query(queries, seen, query);
}

fn push_query(
    queries: &mut Vec<AnalysisQuery>,
    seen: &mut HashSet<(String, u32)>,
    query: AnalysisQuery,
) {
    if !seen.insert((query.file.clone(), query.start)) {
        return;
    }
    queries.push(query);
}

fn module_symbol(name: &str, path: &str, line: u32) -> Symbol {
    Symbol {
        name: name.to_owned(),
        kind: "module".to_owned(),
        path: path.to_owned(),
        start_line: line,
        end_line: line,
        signature_end_line: line,
        signature: String::new(),
        enclosing: None,
        body: String::new(),
        body_start: 0,
        address: String::new(),
    }
}

/// `#[test]` is a sibling before the function, the same way `#[path]` sits before `mod`.
fn has_test_attribute(item: Node<'_>, src: &str) -> bool {
    let mut prev = item.prev_named_sibling();
    while let Some(node) = prev {
        match node.kind() {
            "attribute_item" => {
                if attribute_is_test(node, src) {
                    return true;
                }
                prev = node.prev_named_sibling();
            }
            "line_comment" | "block_comment" => prev = node.prev_named_sibling(),
            _ => return false,
        }
    }
    false
}

fn attribute_is_test(item: Node<'_>, src: &str) -> bool {
    let mut cursor = item.walk();
    let Some(attr) = item
        .named_children(&mut cursor)
        .find(|child| child.kind() == "attribute")
    else {
        return false;
    };
    let mut names = attr.walk();
    let Some(path) = attr.named_children(&mut names).next() else {
        return false;
    };
    match path.kind() {
        "identifier" => node_text(src, path) == "test",
        "scoped_identifier" => {
            let Some(name) = path.child_by_field_name("name") else {
                return false;
            };
            if node_text(src, name) != "test" {
                return false;
            }
            let Some(head) = path.child_by_field_name("path") else {
                return false;
            };
            matches!(node_text(src, head), "tokio" | "async_std")
        }
        _ => false,
    }
}

fn path_attribute(item: Node<'_>, src: &str) -> Option<String> {
    let mut prev = item.prev_named_sibling();
    while let Some(node) = prev {
        match node.kind() {
            "attribute_item" => {
                if let Some(path) = attribute_path_value(node, src) {
                    return Some(path);
                }
                prev = node.prev_named_sibling();
            }
            "line_comment" | "block_comment" => prev = node.prev_named_sibling(),
            _ => break,
        }
    }
    None
}

fn attribute_path_value(item: Node<'_>, src: &str) -> Option<String> {
    let mut cursor = item.walk();
    let attr = item
        .named_children(&mut cursor)
        .find(|child| child.kind() == "attribute")?;
    let mut names = attr.walk();
    let head = attr.named_children(&mut names).next()?;
    if node_text(src, head) != "path" {
        return None;
    }
    let value = attr.child_by_field_name("value")?;
    let text = node_text(src, value).trim();
    let inner = text
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(text);
    if inner.is_empty() || inner.contains('\n') {
        None
    } else {
        Some(inner.to_owned())
    }
}

#[derive(Clone, Copy)]
enum ModuleFileKind {
    CrateRoot,
    Submodule,
}

fn child_dir(file: &str, kind: ModuleFileKind) -> String {
    let parent = parent_dir(file);
    if matches!(kind, ModuleFileKind::CrateRoot) || file.ends_with("/mod.rs") || file == "mod.rs" {
        return parent;
    }
    let stem = file.rsplit('/').next().unwrap_or(file);
    let stem = stem.trim_end_matches(".rs");
    join_rel(&parent, stem)
}

#[derive(Default)]
struct CrateRoots {
    files: BTreeSet<String>,
    // Binary root -> (extern crate name, library root) within one package.
    libraries: HashMap<String, (String, String)>,
}

fn crate_roots(manifests: &BTreeMap<String, String>, present: &BTreeSet<String>) -> CrateRoots {
    let mut roots = CrateRoots::default();
    for (dir, manifest) in manifests {
        if let Ok(doc) = toml_edit::Document::parse(manifest) {
            roots.add_package(dir, doc.as_table(), present);
        } else {
            // Keep local navigation usable during an incomplete manifest edit.
            roots.add_defaults(dir, present);
        }
    }
    if manifests.is_empty() {
        roots.add_defaults("", present);
    }
    roots
}

impl CrateRoots {
    fn add_defaults(&mut self, dir: &str, present: &BTreeSet<String>) {
        for candidate in ["src/lib.rs", "src/main.rs"] {
            let file = join_rel(dir, candidate);
            if present.contains(&file) {
                self.files.insert(file);
            }
        }
    }

    fn add_package(&mut self, dir: &str, doc: &toml_edit::Table, present: &BTreeSet<String>) {
        let package = doc.get("package");
        let lib = doc.get("lib");
        let bins = doc.get("bin").and_then(toml_edit::Item::as_array_of_tables);
        if package.is_none() && lib.is_none() && bins.is_none() {
            return;
        }
        let package_name = package.and_then(|p| p.get("name")?.as_str());
        let lib_path = lib
            .and_then(|l| l.get("path")?.as_str())
            .unwrap_or("src/lib.rs");
        let library = normalize_rel(&join_rel(dir, lib_path));
        let autolib = package
            .and_then(|p| p.get("autolib")?.as_bool())
            .unwrap_or(true);
        let library_name = if (autolib || lib.is_some()) && present.contains(&library) {
            self.files.insert(library.clone());
            lib.and_then(|l| l.get("name")?.as_str())
                .or(package_name)
                .map(|name| name.replace('-', "_"))
        } else {
            None
        };

        let mut add_binary = |file: String| {
            if present.contains(&file) {
                self.files.insert(file.clone());
                if let Some(name) = &library_name {
                    self.libraries.insert(file, (name.clone(), library.clone()));
                }
            }
        };
        for bin in bins.into_iter().flatten() {
            if let Some(path) = bin.get("path").and_then(toml_edit::Item::as_str) {
                add_binary(normalize_rel(&join_rel(dir, path)));
            } else if let Some(name) = bin.get("name").and_then(toml_edit::Item::as_str) {
                if Some(name) == package_name {
                    add_binary(join_rel(dir, "src/main.rs"));
                }
                add_binary(join_rel(dir, &format!("src/bin/{name}.rs")));
                add_binary(join_rel(dir, &format!("src/bin/{name}/main.rs")));
            }
        }
        // Modern Cargo still discovers src/main.rs alongside explicit [[bin]] entries.
        let autobins = package
            .and_then(|p| p.get("autobins")?.as_bool())
            .unwrap_or_else(|| {
                bins.is_none()
                    || package
                        .and_then(|p| p.get("edition"))
                        .is_some_and(|e| e.as_str() != Some("2015"))
            });
        if autobins {
            add_binary(join_rel(dir, "src/main.rs"));
            let prefix = join_rel(dir, "src/bin/");
            for file in present
                .range(prefix.clone()..)
                .take_while(|p| p.starts_with(&prefix))
            {
                let rel = &file[prefix.len()..];
                if (!rel.contains('/')
                    && Path::new(rel)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("rs")))
                    || rel
                        .split_once('/')
                        .is_some_and(|(_, rest)| rest == "main.rs")
                {
                    add_binary(file.clone());
                }
            }
        }
    }
}

fn node_text<'a>(src: &'a str, node: Node<'_>) -> &'a str {
    let start = node.start_byte();
    let end = node.end_byte();
    if end <= src.len() && src.is_char_boundary(start) && src.is_char_boundary(end) {
        &src[start..end]
    } else {
        ""
    }
}

fn line_of(src: &str, byte: u32) -> u32 {
    let byte = usize::try_from(byte).unwrap_or(0).min(src.len());
    u32::try_from(src[..byte].bytes().filter(|item| *item == b'\n').count()).unwrap_or(0) + 1
}

fn parent_dir(file: &str) -> String {
    match file.rfind('/') {
        Some(index) => file[..index].to_owned(),
        None => String::new(),
    }
}

fn join_rel(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else if name.is_empty() {
        dir.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn normalize_rel(path: &str) -> String {
    let mut out = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out.join("/")
}
