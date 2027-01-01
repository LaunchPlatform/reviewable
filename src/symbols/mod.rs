//! Name index of a pinned commit or working tree, built from the published file model.
//!
//! Resolution is textual. It is not a typechecker. A click uses the symbol
//! address, so two bindings that share a display name stay distinct.
//!
//! A field or attribute name is the grammar node for the name after `.`
//! (`field_identifier` in Rust, the `attribute` field in Python, and
//! `property_identifier` in JavaScript and TypeScript). That name resolves
//! only to an indexed field. It does not use a `let`, parameter, or const
//! local, and it does not jump when no field is indexed. One indexed field
//! is that jump, including a field declared in another file. Several fields
//! that share the name stay a candidate list. A call `obj.name()`
//! does not use that local. It resolves only when one function address wins.
//! A method call on an unknown receiver stays unresolved, so it does not jump
//! to a different function that shares the name. A `self` call in an impl
//! resolves to a method of that same type, including one declared in another
//! impl block or another file, however that impl writes the type's path. A
//! value use of the name still resolves to the local.

#[cfg(test)]
mod audit;
mod call_graph;
mod call_sites;
#[cfg(test)]
mod identity_tests;
mod index_files;
mod modules;
mod occurrences;
mod packed;
mod references;
pub(crate) use modules::is_path_keyword;
mod resolve;
pub(crate) use resolve::toolbar_symbol;
mod rust_types;
#[cfg(test)]
mod snapshot_tests;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use reviewable_model::Address;
use reviewable_model::KIND_FN;
use reviewable_model::KIND_IFACE;
use reviewable_model::KIND_MOD;
use reviewable_model::KIND_VAR;
use reviewable_model::NONE;
use reviewable_model::PackedFile;
use reviewable_model::PackedSym;
use reviewable_model::TreeModel;
use reviewable_model::line_span_address;
use reviewable_model::symbol_address;

use index_files::IndexedSource;
use index_files::index_snapshot;

pub(crate) use modules::AnalysisQuery;
pub(crate) use modules::SemanticLink;

pub(crate) use call_sites::LocatedCall;
pub(crate) use call_sites::node_symbol_name;
pub(crate) use call_sites::sites_for_edge;
pub(crate) use occurrences::SymbolMark;
pub(crate) use references::ReferenceAccess;
pub(crate) use references::ReferenceList;
pub(crate) use references::ReferenceLookup;
pub(crate) use references::ReferenceSite;

/// Shared filter for caller maps and symbol uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TestVisibility {
    #[default]
    ProductionOnly,
    IncludeTests,
}

use packed::line_of_byte;

const MAX_SYMBOLS_PER_FILE: usize = 2_000;
const MAX_BODY: usize = 8 * 1024;
const SIGNATURE_CAP: usize = 160;

/// How a clicked name is used. The grammar decides this, not the spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NameRole {
    /// Variable, parameter, or other value name.
    Value,
    /// Name after `.` that is not the function being called.
    Field,
    /// `obj.name(`, a call rather than a field read.
    Method,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Symbol {
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) path: String,
    pub(crate) start_line: u32,
    pub(crate) end_line: u32,
    pub(crate) signature_end_line: u32,
    pub(crate) signature: String,
    pub(crate) enclosing: Option<String>,
    pub(crate) body: String,
    /// Byte in the blob where `body` starts. Reference addresses add a call's
    /// offset inside that body.
    pub(crate) body_start: u32,
    pub(crate) address: String,
}

impl Symbol {
    pub(crate) fn is_function(&self) -> bool {
        self.kind == FUNCTION
    }

    pub(crate) fn is_field(&self) -> bool {
        self.kind == FIELD
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CallSite {
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) line: u32,
    pub(crate) address: String,
    /// This function is declared with `#[test]`, `#[tokio::test]`, or `#[async_std::test]`.
    pub(crate) test: bool,
}

/// How one function reaches another.
///
/// [`CallEdgeKind::Direct`] is a call expression. [`CallEdgeKind::Value`] is
/// the function passed as a value. The kind is stored on the call, not inferred
/// from the display name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CallEdgeKind {
    Direct,
    Value,
}

#[derive(Clone, Debug)]
pub(crate) struct CallPath {
    pub(crate) target: String,
    /// Reviewable address of the one symbol this path describes. Empty when
    /// the name does not select one function.
    pub(crate) address: String,
    pub(crate) chains: Vec<Vec<CallSite>>,
    /// Direct callees of [`Self::address`] only. The caller diagram does not
    /// draw these boxes. Callers of this path, including tests, read the list.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the caller diagram does not draw callees yet")
    )]
    pub(crate) callees: Vec<CallSite>,
    pub(crate) truncated: bool,
    pub(crate) definitions: usize,
}

impl CallPath {
    /// Callers that are tests are removed. A test above a production caller is
    /// dropped from that chain. The production caller stays.
    pub(crate) fn without_tests(&self) -> Self {
        let mut chains: Vec<Vec<CallSite>> = Vec::new();
        for chain in &self.chains {
            let Some(next) = chain_without_tests(chain) else {
                continue;
            };
            if chains.iter().any(|seen| same_chain(seen, &next)) {
                continue;
            }
            chains.push(next);
        }
        Self {
            chains,
            ..self.clone()
        }
    }
}

fn chain_without_tests(chain: &[CallSite]) -> Option<Vec<CallSite>> {
    let (target, callers) = chain.split_last()?;
    let Some((direct, grands)) = callers.split_last() else {
        return Some(chain.to_vec());
    };
    if direct.test {
        return None;
    }
    let mut next = Vec::new();
    for grand in grands {
        if !grand.test {
            next.push(grand.clone());
        }
    }
    next.push(direct.clone());
    next.push(target.clone());
    Some(next)
}

fn same_chain(left: &[CallSite], right: &[CallSite]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            left.name == right.name
                && left.path == right.path
                && left.line == right.line
                && left.address == right.address
        })
}

#[derive(Clone, Debug, Default)]
struct CallGraphIndex {
    /// Target function symbol index -> deduplicated caller function indices
    /// from `tree.calls` and typed/semantic extra calls.
    callers: HashMap<usize, Vec<usize>>,
    /// Origin function symbol index -> deduplicated callee function indices
    /// from `tree.calls` and typed/semantic extra calls.
    callees: HashMap<usize, Vec<usize>>,
    /// `(caller_symbol_index, target_symbol_index)` -> byte spans `(start, end)`
    /// from `tree.calls` and typed/semantic extra calls.
    edge_spans: HashMap<(usize, usize), Vec<(u32, u32)>>,
    /// `(caller_symbol_index, target_symbol_index)` -> precomputed edge kind (`Direct` vs `Value`).
    edge_kinds: HashMap<(usize, usize), CallEdgeKind>,
}

impl CallGraphIndex {
    fn build(
        symbols: &[Symbol],
        tree: &TreeModel,
        extra_calls: &[&modules::ResolvedCall],
        cancel: &AtomicBool,
    ) -> Self {
        let mut out = Self::default();
        if symbols.is_empty() {
            return out;
        }
        if !tree.calls.is_empty() {
            let mut fn_by_locator: HashMap<(&str, &str), usize> = HashMap::new();
            for (index, symbol) in symbols.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return out;
                }
                if !symbol.is_function() {
                    continue;
                }
                if let Some((_, fragment)) = symbol.address.rsplit_once('#') {
                    fn_by_locator
                        .entry((symbol.path.as_str(), fragment))
                        .or_insert(index);
                }
            }
            if !fn_by_locator.is_empty() {
                for call in &tree.calls {
                    if cancel.load(Ordering::Relaxed) {
                        return out;
                    }
                    let Some((target_path, target_fragment)) = call.target.rsplit_once('#') else {
                        continue;
                    };
                    let Some(&target_index) = fn_by_locator.get(&(target_path, target_fragment))
                    else {
                        continue;
                    };
                    let Some(origin_path) = tree.paths.get(crate::idx(call.path_index)) else {
                        continue;
                    };
                    let Some(origin_fragment) = call.origin.strip_prefix('#') else {
                        continue;
                    };
                    let Some(&origin_index) =
                        fn_by_locator.get(&(origin_path.as_str(), origin_fragment))
                    else {
                        continue;
                    };
                    let kind = if call.value {
                        CallEdgeKind::Value
                    } else {
                        CallEdgeKind::Direct
                    };
                    out.record_edge(origin_index, target_index, (call.start, call.end), kind);
                }
            }
        }
        for call in extra_calls {
            if cancel.load(Ordering::Relaxed) {
                return out;
            }
            if symbols.get(call.caller_index).is_none() || symbols.get(call.target_index).is_none()
            {
                continue;
            }
            let kind = if call.value {
                CallEdgeKind::Value
            } else {
                CallEdgeKind::Direct
            };
            out.record_edge(
                call.caller_index,
                call.target_index,
                (call.start, call.end),
                kind,
            );
        }
        out
    }

    fn record_edge(
        &mut self,
        caller_index: usize,
        target_index: usize,
        span: (u32, u32),
        kind: CallEdgeKind,
    ) {
        let edge = (caller_index, target_index);
        let spans = self.edge_spans.entry(edge).or_default();
        if spans.is_empty() {
            self.callers
                .entry(target_index)
                .or_default()
                .push(caller_index);
            self.callees
                .entry(caller_index)
                .or_default()
                .push(target_index);
        }
        spans.push(span);
        match kind {
            CallEdgeKind::Value => {
                self.edge_kinds.entry(edge).or_insert(CallEdgeKind::Value);
            }
            CallEdgeKind::Direct => {
                self.edge_kinds.insert(edge, CallEdgeKind::Direct);
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SymbolIndex {
    language_hovers: std::collections::BTreeMap<
        crate::analysis::AnalyzerKind,
        Arc<crate::analysis::hover::Client>,
    >,
    pub(crate) rust_hover: Option<Arc<crate::analysis::hover::Client>>,
    pub(crate) symbols: Vec<Symbol>,
    by_name: HashMap<String, Vec<usize>>,
    by_address: HashMap<String, usize>,
    fn_by_address: HashMap<String, usize>,
    fn_by_location: HashMap<String, HashMap<u32, usize>>,
    call_graph: CallGraphIndex,
    /// `symbols.len()` at the last [`Self::rebuild`], so tests that push directly
    /// into `symbols` without rebuilding still fall back safely.
    indexed_symbols_len: usize,
    revision: u64,
    files: Vec<Arc<IndexedSource>>,
    file_at: HashMap<String, usize>,
    /// Parallel to `symbols`: file index and packed symbol id.
    origin: Vec<(u32, u32)>,
    /// Inverse of `origin`, so a packed id finds its symbol without a scan.
    position: HashMap<(u32, u32), usize>,
    tree: Arc<TreeModel>,
    modules: modules::ModuleIndex,
    /// Parallel to `symbols`. One entry per use, including the preview's syntax colors.
    ref_sites: Arc<[Vec<references::StoredRef>]>,
    /// Type mentions by file and byte, including unresolved mentions.
    type_sites: Arc<[Vec<references::TypeSite>]>,
    /// Highlight of each indexed file. Built with the index, so a reference
    /// click does not parse.
    highlights: Arc<HashMap<String, crate::highlight::Highlighted>>,
    pub(crate) files_indexed: usize,
    pub(crate) files_skipped: usize,
    pub(crate) truncated: bool,
}

pub(crate) struct Resolved<'a> {
    pub(crate) best: &'a Symbol,
    pub(crate) alternatives: Vec<&'a Symbol>,
    /// One definition won. Several candidates do not pick a file by path.
    pub(crate) unique: bool,
}

impl SymbolIndex {
    pub(crate) fn set_hover(
        &mut self,
        kind: crate::analysis::AnalyzerKind,
        client: Option<Arc<crate::analysis::hover::Client>>,
    ) {
        if kind == crate::analysis::AnalyzerKind::Rust {
            self.rust_hover = client;
        } else if let Some(client) = client {
            self.language_hovers.insert(kind, client);
        } else {
            self.language_hovers.remove(&kind);
        }
    }
    pub(crate) fn hover_client(&self, path: &str) -> Option<&Arc<crate::analysis::hover::Client>> {
        let kind = crate::analysis::AnalyzerKind::for_file(path)?;
        if kind == crate::analysis::AnalyzerKind::Rust {
            self.rust_hover.as_ref()
        } else {
            self.language_hovers.get(&kind)
        }
    }

    pub(crate) fn from_source_tree(
        sources: &std::collections::BTreeMap<String, String>,
        oid: &str,
        retention: crate::git::review::Retention,
        cancel: &AtomicBool,
    ) -> Self {
        let mut index = Self::default();
        let start = std::time::Instant::now();
        if crate::timing::enabled() {
            crate::timing::detail(format_args!(
                "pr-index workers={} sources={}",
                crate::parallel::workers("REVIEWABLE_INDEX_THREADS"),
                sources.len()
            ));
        }
        if let Some(snapshot) = index_files::review_tree(sources, retention, cancel)
            && index.project_cancellable(Some(oid), snapshot, cancel, &mut |_| {})
        {
            crate::timing::detail(format_args!(
                "navigation_ms={} files={} symbols={} queries={}",
                start.elapsed().as_millis(),
                index.files_indexed,
                index.symbols.len(),
                index.semantic_queries().len()
            ));
        }
        index
    }

    pub(crate) fn from_source_file(
        path: &str,
        source: &crate::highlight::Blob,
        oid: &str,
        cancel: &AtomicBool,
    ) -> Self {
        let mut index = Self::default();
        if let Some(snapshot) = index_files::single_file(path, source, cancel) {
            index.project_cancellable(Some(oid), snapshot, cancel, &mut |_| {});
        }
        index
    }

    fn indices_fresh(&self) -> bool {
        self.indexed_symbols_len == self.symbols.len()
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn symbol_index_by_address(&self, address: &str) -> Option<usize> {
        if address.is_empty() {
            return None;
        }
        if self.indices_fresh() {
            return self.by_address.get(address).copied();
        }
        self.symbols
            .iter()
            .position(|symbol| symbol.address == address)
    }

    pub(crate) fn symbol_by_address(&self, address: &str) -> Option<&Symbol> {
        self.symbols.get(self.symbol_index_by_address(address)?)
    }

    pub(crate) fn symbol_at(&self, path: &str, line: u32, name: &str) -> Option<&Symbol> {
        if self.indices_fresh() {
            let indices = self.by_name.get(name)?;
            return indices.iter().find_map(|&index| {
                let symbol = self.symbols.get(index)?;
                (symbol.path == path && symbol.start_line == line).then_some(symbol)
            });
        }
        self.symbols
            .iter()
            .find(|symbol| symbol.path == path && symbol.name == name && symbol.start_line == line)
    }

    pub(super) fn function_index_by_address(&self, address: &str) -> Option<usize> {
        if address.is_empty() {
            return None;
        }
        if self.indices_fresh() {
            return self.fn_by_address.get(address).copied();
        }
        self.symbols
            .iter()
            .position(|symbol| symbol.address == address && symbol.is_function())
    }

    pub(super) fn function_index_at(&self, path: &str, line: u32) -> Option<usize> {
        if self.indices_fresh() {
            return self.fn_by_location.get(path)?.get(&line).copied();
        }
        self.symbols.iter().position(|symbol| {
            symbol.path == path && symbol.start_line == line && symbol.is_function()
        })
    }

    pub(super) fn function_index_matching(
        &self,
        path: &str,
        line: u32,
        name: &str,
    ) -> Option<usize> {
        if self.indices_fresh() {
            let indices = self.by_name.get(name)?;
            return indices.iter().copied().find(|&index| {
                self.symbols.get(index).is_some_and(|symbol| {
                    symbol.is_function() && symbol.path == path && symbol.start_line == line
                })
            });
        }
        self.symbols.iter().position(|symbol| {
            symbol.is_function()
                && symbol.name == name
                && symbol.path == path
                && symbol.start_line == line
        })
    }

    pub(crate) fn enclosing_function(&self, path: &str, line: u32) -> Option<&Symbol> {
        self.symbols
            .iter()
            .filter(|symbol| {
                symbol.path == path
                    && symbol.is_function()
                    && symbol.start_line <= line
                    && line <= symbol.end_line
            })
            .min_by_key(|symbol| symbol.end_line.saturating_sub(symbol.start_line))
    }

    fn symbol_position(&self, file_index: u32, packed_id: u32) -> Option<usize> {
        self.position.get(&(file_index, packed_id)).copied()
    }

    fn symbol_in(&self, file_index: usize, id: u32) -> Option<&Symbol> {
        let file_index = u32::try_from(file_index).ok()?;
        self.symbols.get(self.symbol_position(file_index, id)?)
    }

    fn packed(&self, path: &str) -> Option<&PackedFile> {
        let index = self.file_at.get(path).copied()?;
        self.files.get(index).map(|file| &file.model)
    }

    fn name_byte(&self, symbol_index: usize) -> u32 {
        let Some((file, id)) = self.origin.get(symbol_index).copied() else {
            return u32::MAX;
        };
        self.files
            .get(crate::idx(file))
            .and_then(|file| file.model.symbols.get(crate::idx(id)))
            .map_or(u32::MAX, |symbol| symbol.name_byte)
    }

    fn project_cancellable<F>(
        &mut self,
        oid: Option<&str>,
        scanned: index_files::SnapshotIndex,
        cancel: &AtomicBool,
        report: &mut F,
    ) -> bool
    where
        F: FnMut(IndexProgress),
    {
        if scanned.truncated {
            self.truncated = true;
        }
        self.files_skipped = scanned.files_skipped;
        self.tree = Arc::new(scanned.tree);
        for file in scanned.files {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            if file.model.symbols.len() > MAX_SYMBOLS_PER_FILE {
                self.truncated = true;
            }
            let file_index = u32::try_from(self.files.len()).unwrap_or(u32::MAX);
            let base = oid.map_or_else(
                || Address::worktree(&file.path),
                |id| Address::commit(id, &file.path),
            );
            for (packed_id, symbol) in file.model.symbols.iter().copied().enumerate() {
                let id = u32::try_from(packed_id).unwrap_or(NONE);
                let name = file
                    .model
                    .strings
                    .get(crate::idx(symbol.name))
                    .cloned()
                    .unwrap_or_else(|| "_".to_owned());
                let address = symbol_address(&base, &file.model, id).unwrap_or_default();
                self.position.insert((file_index, id), self.symbols.len());
                self.origin.push((file_index, id));
                self.symbols
                    .push(project_symbol(&file, &symbol, &name, address));
            }
            self.file_at.insert(file.path.clone(), self.files.len());
            self.files.push(file);
        }
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        self.files_indexed = self.files.len();
        report(IndexProgress {
            stage: IndexStage::ResolvingModules,
            indexed: self.files_indexed,
            total: Some(self.files_indexed),
        });
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        self.rebuild();
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        self.attach_modules(&scanned.manifests, oid, cancel);
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        self.rebuild_call_graph_cancellable(cancel);
        !cancel.load(Ordering::Relaxed)
    }

    fn rebuild(&mut self) {
        self.by_name.clear();
        self.by_address.clear();
        self.fn_by_address.clear();
        self.fn_by_location.clear();
        for (index, symbol) in self.symbols.iter().enumerate() {
            self.by_name
                .entry(symbol.name.clone())
                .or_default()
                .push(index);
            if !symbol.address.is_empty() {
                self.by_address
                    .entry(symbol.address.clone())
                    .or_insert(index);
                if symbol.is_function() {
                    self.fn_by_address
                        .entry(symbol.address.clone())
                        .or_insert(index);
                }
            }
            if symbol.is_function() {
                self.fn_by_location
                    .entry(symbol.path.clone())
                    .or_default()
                    .entry(symbol.start_line)
                    .or_insert(index);
            }
        }
        // Build references and call edges once, after all syntax resolvers
        // have attached their targets for this snapshot.
        self.indexed_symbols_len = self.symbols.len();
        self.revision = self.revision.saturating_add(1);
    }

    #[cfg(test)]
    pub(super) fn rebuild_call_graph(&mut self) {
        self.rebuild_call_graph_cancellable(&AtomicBool::new(false));
    }

    fn rebuild_call_graph_cancellable(&mut self, cancel: &AtomicBool) {
        let extra = self.extra_calls();
        self.call_graph = CallGraphIndex::build(&self.symbols, &self.tree, &extra, cancel);
        self.rebuild_references(cancel);
    }
}

/// Phase of snapshot symbol indexing reported to the progress UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndexStage {
    Collecting,
    Indexing,
    BuildingTree,
    ResolvingModules,
}

/// Snapshot of progress emitted by [`IndexBatch::build`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IndexProgress {
    pub(crate) stage: IndexStage,
    pub(crate) indexed: usize,
    pub(crate) total: Option<usize>,
}

/// Result of a cancellable repository symbol index run.
#[derive(Debug)]
pub(crate) enum IndexOutcome {
    Ready(Box<SymbolIndex>),
    Cancelled,
}

#[cfg(test)]
pub(crate) fn index_repo(root: &Path) -> SymbolIndex {
    let cache = reviewable_model::Cache::project();
    index_repo_cached(root, cache.as_ref())
}

#[cfg(test)]
pub(crate) fn index_repo_cached(
    root: &Path,
    cache: Option<&reviewable_model::Cache>,
) -> SymbolIndex {
    let cancel = AtomicBool::new(false);
    match index_repo_cached_with_progress(root, cache, &cancel, |_| {}) {
        IndexOutcome::Ready(index) => *index,
        IndexOutcome::Cancelled => SymbolIndex::default(),
    }
}

/// One worker indexes the worktree or the two sides of a comparison.
/// Keep the first side's blob ids after handing its index to the UI, so
/// the second side's cache maintenance cannot discard them.
pub(crate) struct IndexBatch<'a> {
    root: &'a Path,
    cancel: &'a AtomicBool,
    cache: Option<reviewable_model::Cache>,
    budget: Option<u64>,
    protected: Vec<String>,
    shared: index_files::SharedFiles,
}

impl<'a> IndexBatch<'a> {
    pub(crate) fn new(root: &'a Path, cancel: &'a AtomicBool) -> Self {
        Self {
            root,
            cancel,
            cache: reviewable_model::Cache::project(),
            budget: std::env::var("REVIEWABLE_CACHE_BYTES")
                .ok()
                .and_then(|s| s.parse().ok()),
            protected: Vec::new(),
            shared: index_files::SharedFiles::new(),
        }
    }

    pub(crate) fn build(
        &mut self,
        oid: Option<&str>,
        report: impl FnMut(IndexProgress),
    ) -> Result<IndexOutcome, String> {
        let outcome = index_shared(
            self.root,
            oid,
            self.cache.as_ref(),
            &mut self.shared,
            self.cancel,
            report,
        )?;
        if self.budget.is_some()
            && let IndexOutcome::Ready(index) = &outcome
        {
            self.protected
                .extend(index.files.iter().map(|file| file.blob_id.clone()));
        }
        Ok(outcome)
    }

    /// Writes use the unbudgeted handle. Walk the cache once per completed batch.
    pub(crate) fn finish(self) {
        if let (Some(cache), Some(bytes)) = (self.cache, self.budget)
            && !self.cancel.load(Ordering::Relaxed)
        {
            let start = std::time::Instant::now();
            let result = cache
                .with_budget(bytes)
                .evict_cancellable(&self.protected, self.cancel);
            if std::env::var("REVIEWABLE_CACHE_DIAGNOSTICS").as_deref() == Ok("1") {
                use std::io::Write as _;
                let _ = writeln!(
                    std::io::stderr().lock(),
                    "cache maintenance budget={bytes} elapsed_ms={} failed={}",
                    start.elapsed().as_millis(),
                    result.is_err()
                );
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn index_repo_cached_with_progress<F>(
    root: &Path,
    cache: Option<&reviewable_model::Cache>,
    cancel: &AtomicBool,
    report: F,
) -> IndexOutcome
where
    F: FnMut(IndexProgress),
{
    // Only commit enumeration can fail. Worktree scans skip unreadable files.
    index_cached(root, None, cache, cancel, report).unwrap_or(IndexOutcome::Cancelled)
}

#[cfg(test)]
fn index_cached<F>(
    root: &Path,
    oid: Option<&str>,
    cache: Option<&reviewable_model::Cache>,
    cancel: &AtomicBool,
    report: F,
) -> Result<IndexOutcome, String>
where
    F: FnMut(IndexProgress),
{
    index_shared(
        root,
        oid,
        cache,
        &mut index_files::SharedFiles::new(),
        cancel,
        report,
    )
}

fn index_shared<F>(
    root: &Path,
    oid: Option<&str>,
    cache: Option<&reviewable_model::Cache>,
    shared: &mut index_files::SharedFiles,
    cancel: &AtomicBool,
    mut report: F,
) -> Result<IndexOutcome, String>
where
    F: FnMut(IndexProgress),
{
    let Some(scanned) = index_snapshot(root, oid, cache, shared, cancel, &mut report)? else {
        return Ok(IndexOutcome::Cancelled);
    };
    let mut index = SymbolIndex::default();
    if !index.project_cancellable(oid, scanned, cancel, &mut report) {
        return Ok(IndexOutcome::Cancelled);
    }
    Ok(IndexOutcome::Ready(Box::new(index)))
}

fn project_symbol(file: &IndexedSource, symbol: &PackedSym, name: &str, address: String) -> Symbol {
    let start_line = line_of_byte(&file.model, symbol.span_start);
    let end_at = symbol.span_end.saturating_sub(1).max(symbol.span_start);
    let end_line = line_of_byte(&file.model, end_at);
    let sig_at = symbol.sig_end.min(end_at);
    let signature_end_line = line_of_byte(&file.model, sig_at);
    Symbol {
        name: name.to_owned(),
        kind: display_kind(symbol.kind).to_owned(),
        path: file.path.clone(),
        start_line,
        end_line,
        signature_end_line,
        signature: signature_text(&file.source, symbol.span_start, symbol.sig_end),
        enclosing: parent_name(&file.model, symbol.parent),
        body: body_text(&file.source, symbol.sig_end, symbol.span_end),
        body_start: symbol.sig_end,
        address,
    }
}

fn parent_name(file: &PackedFile, parent: u32) -> Option<String> {
    if parent == NONE {
        return None;
    }
    let symbol = file.symbols.get(crate::idx(parent))?;
    file.strings.get(crate::idx(symbol.name)).cloned()
}

fn display_kind(kind: u8) -> &'static str {
    match kind {
        KIND_FN => FUNCTION,
        KIND_VAR => BINDING,
        KIND_IFACE => "interface",
        KIND_MOD => "module",
        other => reviewable_model::kind_name(other),
    }
}

fn slice_bytes(src: &str, start: u32, end: u32) -> &str {
    let start = usize::try_from(start).unwrap_or(0);
    let end = usize::try_from(end).unwrap_or(0);
    if start <= end && end <= src.len() && src.is_char_boundary(start) && src.is_char_boundary(end)
    {
        &src[start..end]
    } else {
        ""
    }
}

fn signature_text(src: &str, start: u32, end: u32) -> String {
    let text = slice_bytes(src, start, end);
    let mut flat = String::new();
    for ch in text.chars() {
        if ch == '\n' || ch == '\r' || ch == '\t' {
            if !flat.ends_with(' ') {
                flat.push(' ');
            }
        } else {
            flat.push(ch);
        }
        if flat.len() >= SIGNATURE_CAP {
            break;
        }
    }
    flat.trim().to_owned()
}

fn body_text(src: &str, start: u32, end: u32) -> String {
    let text = slice_bytes(src, start, end);
    if text.len() <= MAX_BODY {
        return text.to_owned();
    }
    let mut end = MAX_BODY.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// [`Symbol::kind`] of a function or method.
pub(crate) const FUNCTION: &str = "function";
/// [`Symbol::kind`] of a parameter, a local, or a loop variable.
const BINDING: &str = "binding";
/// [`Symbol::kind`] of a struct, enum, class, or property field.
const FIELD: &str = "field";

pub(crate) fn line_note_address(commit: Option<&str>, path: &str, start: u32, end: u32) -> String {
    line_span_address(commit, path, start, end)
}

fn call_targets_symbol(call_target: &str, symbol: &Symbol) -> bool {
    let Some((path, fragment)) = call_target.rsplit_once('#') else {
        return false;
    };
    if path != symbol.path {
        return false;
    }
    let Some((_, address_fragment)) = symbol.address.rsplit_once('#') else {
        return false;
    };
    fragment == address_fragment
}

#[cfg(test)]
mod binding_tests;
