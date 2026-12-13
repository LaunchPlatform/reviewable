//! Name index of a working tree, built from the published file model.
//!
//! Resolution is textual. It is not a typechecker. A click uses the symbol
//! address, so two bindings that share a display name stay distinct.
//!
//! A field or attribute name is the grammar node for the name after `.`
//! (`field_identifier` in Rust, the `attribute` field in Python, and
//! `property_identifier` in JavaScript and TypeScript). That name resolves
//! only to an indexed field. It does not use a `let`, parameter, or const
//! local, and it does not jump when no field is indexed. A call `obj.name()`
//! does not use that local. It resolves only when one function address wins.
//! A method call on an unknown receiver stays unresolved, so it does not jump
//! to a different function that shares the name. A `self` call in an impl
//! resolves to a method of that same type, including one declared in another
//! impl block or another file, however that impl writes the type's path. A
//! value use of the name still resolves to the local.

mod call_graph;
mod call_sites;
#[cfg(test)]
mod identity_tests;
mod index_files;
mod modules;
mod occurrences;
mod packed;
mod resolve;
mod rust_types;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::Path;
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
use index_files::index_worktree_with_progress;

pub(crate) use modules::AnalysisQuery;
pub(crate) use modules::SemanticLink;

pub(crate) use call_sites::LocatedCall;
pub(crate) use call_sites::node_symbol_name;
pub(crate) use call_sites::sites_for_edge;
pub(crate) use occurrences::SymbolMark;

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

#[derive(Debug, Default)]
pub(crate) struct SymbolIndex {
    pub(crate) symbols: Vec<Symbol>,
    by_name: HashMap<String, Vec<usize>>,
    files: Vec<IndexedSource>,
    file_at: HashMap<String, usize>,
    /// Parallel to `symbols`: file index and packed symbol id.
    origin: Vec<(u32, u32)>,
    /// Inverse of `origin`, so a packed id finds its symbol without a scan.
    position: HashMap<(u32, u32), usize>,
    tree: TreeModel,
    modules: modules::ModuleIndex,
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
        root: &Path,
        scanned: index_files::WorktreeIndex,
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
        self.tree = scanned.tree;
        for file in scanned.files {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            if file.model.symbols.len() > MAX_SYMBOLS_PER_FILE {
                self.truncated = true;
            }
            let file_index = u32::try_from(self.files.len()).unwrap_or(u32::MAX);
            let base = Address::worktree(&file.path);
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
        self.rebuild();
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        self.attach_modules(root);
        !cancel.load(Ordering::Relaxed)
    }

    fn rebuild(&mut self) {
        self.by_name.clear();
        for (index, symbol) in self.symbols.iter().enumerate() {
            self.by_name
                .entry(symbol.name.clone())
                .or_default()
                .push(index);
        }
    }
}

/// Phase of worktree symbol indexing reported to the progress UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndexStage {
    Collecting,
    Indexing,
    BuildingTree,
    ResolvingModules,
}

/// Snapshot of progress emitted by [`index_repo_with_progress`].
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

pub(crate) fn index_repo_with_progress<F>(
    root: &Path,
    cancel: &AtomicBool,
    report: F,
) -> IndexOutcome
where
    F: FnMut(IndexProgress),
{
    let cache = reviewable_model::Cache::project();
    index_repo_cached_with_progress(root, cache.as_ref(), cancel, report)
}

pub(crate) fn index_repo_cached_with_progress<F>(
    root: &Path,
    cache: Option<&reviewable_model::Cache>,
    cancel: &AtomicBool,
    mut report: F,
) -> IndexOutcome
where
    F: FnMut(IndexProgress),
{
    if cancel.load(Ordering::Relaxed) {
        return IndexOutcome::Cancelled;
    }
    let Some(scanned) = index_worktree_with_progress(root, cache, cancel, &mut report) else {
        return IndexOutcome::Cancelled;
    };
    if cancel.load(Ordering::Relaxed) {
        return IndexOutcome::Cancelled;
    }
    let mut index = SymbolIndex::default();
    if !index.project_cancellable(root, scanned, cancel, &mut report) {
        return IndexOutcome::Cancelled;
    }
    IndexOutcome::Ready(Box::new(index))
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

fn same_symbol(left: &Symbol, right: &Symbol) -> bool {
    if !left.address.is_empty() && left.address == right.address {
        return true;
    }
    left.path == right.path && left.start_line == right.start_line && left.name == right.name
}

fn call_targets_symbol(call_target: &str, symbol: &Symbol) -> bool {
    let Some((path, fragment)) = call_target.split_once('#') else {
        return false;
    };
    if path != symbol.path {
        return false;
    }
    let Some((_, address_fragment)) = symbol.address.split_once('#') else {
        return false;
    };
    fragment == address_fragment
}

fn origin_is(origin: &str, symbol: &Symbol) -> bool {
    let Some(fragment) = origin.strip_prefix('#') else {
        return false;
    };
    symbol
        .address
        .split_once('#')
        .is_some_and(|(_, address_fragment)| address_fragment == fragment)
}
