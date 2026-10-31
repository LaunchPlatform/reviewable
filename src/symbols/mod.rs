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
mod packed;
mod resolve;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::Path;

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
use index_files::index_worktree;

pub use modules::AnalysisQuery;
pub use modules::SemanticLink;

pub use call_sites::LocatedCall;
pub use call_sites::node_symbol_name;
pub use call_sites::sites_for_edge;

use packed::line_of_byte;

const MAX_SYMBOLS_PER_FILE: usize = 2_000;
const MAX_BODY: usize = 8 * 1024;
const SIGNATURE_CAP: usize = 160;

/// How a clicked name is used. The grammar decides this, not the spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameRole {
    /// Variable, parameter, or other value name.
    Value,
    /// Name after `.` that is not the function being called.
    Field,
    /// `obj.name(`, a call rather than a field read.
    Method,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: String,
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub signature_end_line: u32,
    pub signature: String,
    pub enclosing: Option<String>,
    pub body: String,
    /// Byte in the blob where `body` starts. Reference addresses add a call's
    /// offset inside that body.
    pub body_start: u32,
    pub address: String,
}

impl Symbol {
    pub fn is_function(&self) -> bool {
        self.kind == FUNCTION
    }

    pub fn is_field(&self) -> bool {
        self.kind == FIELD
    }

    pub fn is_binding(&self) -> bool {
        self.kind == BINDING
    }
}

#[derive(Clone, Debug)]
pub struct CallSite {
    pub name: String,
    pub path: String,
    pub line: u32,
    pub address: String,
    /// This function is declared with `#[test]`, `#[tokio::test]`, or `#[async_std::test]`.
    pub test: bool,
}

/// How one function reaches another.
///
/// [`CallEdgeKind::Direct`] is a call expression. [`CallEdgeKind::Value`] is
/// the function passed as a value. The kind is stored on the call, not inferred
/// from the display name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallEdgeKind {
    Direct,
    Value,
}

#[derive(Clone, Debug)]
pub struct CallPath {
    pub target: String,
    /// Reviewable address of the one symbol this path describes. Empty when
    /// the name does not select one function.
    pub address: String,
    pub chains: Vec<Vec<CallSite>>,
    /// Direct callees of [`Self::address`] only. The caller diagram does not
    /// draw these boxes. Callers of this path, including tests, read the list.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the caller diagram does not draw callees yet")
    )]
    pub callees: Vec<CallSite>,
    pub truncated: bool,
    pub definitions: usize,
}

impl CallPath {
    /// Callers that are tests are removed. A test above a production caller is
    /// dropped from that chain. The production caller stays.
    pub fn without_tests(&self) -> Self {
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
pub struct SymbolIndex {
    pub symbols: Vec<Symbol>,
    by_name: HashMap<String, Vec<usize>>,
    files: Vec<IndexedSource>,
    file_at: HashMap<String, usize>,
    /// Parallel to `symbols`: file index and packed symbol id.
    origin: Vec<(u32, u32)>,
    /// Inverse of `origin`, so a packed id finds its symbol without a scan.
    position: HashMap<(u32, u32), usize>,
    tree: TreeModel,
    modules: modules::ModuleIndex,
    pub files_indexed: usize,
    pub files_skipped: usize,
    pub truncated: bool,
}

pub struct Resolved<'a> {
    pub best: &'a Symbol,
    pub alternatives: Vec<&'a Symbol>,
    /// One definition won. Several candidates do not pick a file by path.
    pub unique: bool,
}

impl SymbolIndex {
    pub fn enclosing_function(&self, path: &str, line: u32) -> Option<&Symbol> {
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
            .get(file as usize)
            .and_then(|file| file.model.symbols.get(id as usize))
            .map(|symbol| symbol.name_byte)
            .unwrap_or(u32::MAX)
    }

    fn project(&mut self, root: &Path, scanned: index_files::WorktreeIndex) {
        if scanned.truncated {
            self.truncated = true;
        }
        self.files_skipped = scanned.files_skipped;
        self.tree = scanned.tree;
        for file in scanned.files {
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
                    .get(symbol.name as usize)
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
        self.files_indexed = self.files.len();
        self.rebuild();
        self.attach_modules(root);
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

pub fn index_repo(root: &Path) -> SymbolIndex {
    let cache = reviewable_model::Cache::project();
    index_repo_cached(root, cache.as_ref())
}

pub fn index_repo_cached(root: &Path, cache: Option<&reviewable_model::Cache>) -> SymbolIndex {
    let mut index = SymbolIndex::default();
    index.project(root, index_worktree(root, cache));
    index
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
    let symbol = file.symbols.get(parent as usize)?;
    if parent == NONE {
        return None;
    }
    file.strings.get(symbol.name as usize).cloned()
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
pub const FUNCTION: &str = "function";
/// [`Symbol::kind`] of a parameter, a local, or a loop variable.
const BINDING: &str = "binding";
/// [`Symbol::kind`] of a struct, enum, class, or property field.
const FIELD: &str = "field";

pub fn line_note_address(commit: Option<&str>, path: &str, start: u32, end: u32) -> String {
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
