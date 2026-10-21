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
//! impl block. A value use of the name still resolves to the local.

use std::collections::HashMap;
use std::path::Path;

use reviewable_model::Address;
use reviewable_model::Focus;
use reviewable_model::KIND_FIELD;
use reviewable_model::KIND_FN;
use reviewable_model::KIND_IFACE;
use reviewable_model::KIND_MOD;
use reviewable_model::KIND_VAR;
use reviewable_model::NONE;
use reviewable_model::PackedFile;
use reviewable_model::PackedSym;
use reviewable_model::ResolvedId;
use reviewable_model::TreeDef;
use reviewable_model::TreeModel;
use reviewable_model::line_span_address;
use reviewable_model::resolve_kept;
use reviewable_model::symbol_address;

use crate::index_files::IndexedSource;
use crate::index_files::index_worktree;

pub use reviewable_model::MAX_FILE_BYTES;

const MAX_SYMBOLS_PER_FILE: usize = 2_000;
const MAX_BODY: usize = 8 * 1024;
const MAX_DIRECT: usize = 8;
const MAX_GRAND: usize = 3;
const MAX_CHAINS: usize = 16;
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

#[derive(Clone, Debug)]
pub struct CallSite {
    pub name: String,
    pub path: String,
    pub line: u32,
    pub address: String,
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
    #[allow(dead_code)]
    pub callees: Vec<CallSite>,
    pub truncated: bool,
    pub definitions: usize,
}

#[derive(Debug, Default)]
pub struct SymbolIndex {
    pub symbols: Vec<Symbol>,
    by_name: HashMap<String, Vec<usize>>,
    files: Vec<IndexedSource>,
    file_at: HashMap<String, usize>,
    /// Parallel to `symbols`: file index and packed symbol id.
    origin: Vec<(u32, u32)>,
    tree: TreeModel,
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
    pub fn resolve<'a>(&'a self, name: &str, from_file: &str) -> Option<Resolved<'a>> {
        self.resolve_at(name, from_file, None)
    }

    /// Nearest enclosing binding, then the same file, then another file.
    ///
    /// Value uses ignore field definitions. A field name uses [`resolve_role`]
    /// with [`NameRole::Field`].
    pub fn resolve_at<'a>(
        &'a self,
        name: &str,
        from_file: &str,
        line: Option<u32>,
    ) -> Option<Resolved<'a>> {
        self.resolve_role(name, from_file, line, NameRole::Value)
    }

    /// Resolve `name` as a value, a field access, or a method call.
    ///
    /// Field access prefers the earliest field in `from_file` and lists the
    /// other fields. Bindings are not candidates. No indexed field means no
    /// match. A same-file scope hit is unique even when another file repeats
    /// the name. Several remaining definitions stay a candidate list.
    pub fn resolve_role<'a>(
        &'a self,
        name: &str,
        from_file: &str,
        line: Option<u32>,
        role: NameRole,
    ) -> Option<Resolved<'a>> {
        self.resolve_at_column(name, from_file, line, None, role)
    }

    /// Grammar role of the name that starts at `byte_col` on `line`.
    pub fn role_at(&self, path: &str, line: u32, byte_col: u32) -> NameRole {
        let Some(file) = self.packed(path) else {
            return NameRole::Value;
        };
        let byte = byte_on_line(file, line, byte_col);
        if span_hit(&file.method_spans, byte) {
            NameRole::Method
        } else if span_hit(&file.field_spans, byte) {
            NameRole::Field
        } else {
            NameRole::Value
        }
    }

    /// Resolve the occurrence of `name` at this column.
    pub fn resolve_at_byte<'a>(
        &'a self,
        name: &str,
        from_file: &str,
        line: u32,
        byte_col: u32,
    ) -> Option<Resolved<'a>> {
        let role = self.role_at(from_file, line, byte_col);
        self.resolve_at_column(name, from_file, Some(line), Some(byte_col), role)
    }

    /// Hover toolbar names: indexed definitions, not local bindings or fields.
    ///
    /// `column` is the name byte on `line`, the same occurrence Ctrl/Cmd-click
    /// resolves. A definition's scope covers that byte, so the definition stays
    /// the hit when another file reuses the display name. Several remaining
    /// in-scope candidates do not offer a jump. Without a column, the line's
    /// last byte is the occurrence.
    pub fn shows_toolbar(
        &self,
        name: &str,
        from_file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
    ) -> bool {
        self.resolve_at_column(name, from_file, line, column, role)
            .is_some_and(|resolved| {
                resolved.unique && resolved.best.kind != BINDING && resolved.best.kind != FIELD
            })
    }

    /// The definition that sits on this line, with the other matches listed.
    pub fn pin<'a>(&'a self, name: &str, path: &str, line: u32) -> Option<Resolved<'a>> {
        let hits = self.by_name.get(name)?;
        let symbols: Vec<&Symbol> = hits.iter().map(|index| &self.symbols[*index]).collect();
        let position = symbols
            .iter()
            .position(|symbol| {
                symbol.path == path && symbol.start_line == line && symbol.kind == FIELD
            })
            .or_else(|| {
                symbols
                    .iter()
                    .position(|symbol| symbol.path == path && symbol.start_line == line)
            })?;
        let best = symbols[position];
        let role = if best.kind == FIELD {
            NameRole::Field
        } else {
            NameRole::Value
        };
        let alternatives = symbols
            .into_iter()
            .enumerate()
            .filter(|(index, symbol)| {
                *index != position && display_keeps(symbol.kind.as_str(), role)
            })
            .map(|(_, symbol)| symbol)
            .take(8)
            .collect();
        Some(Resolved {
            best,
            alternatives,
            unique: true,
        })
    }

    pub fn enclosing_function(&self, path: &str, line: u32) -> Option<&Symbol> {
        self.symbols
            .iter()
            .filter(|symbol| {
                symbol.path == path
                    && symbol.kind == "function"
                    && symbol.start_line <= line
                    && line <= symbol.end_line
            })
            .min_by_key(|symbol| symbol.end_line.saturating_sub(symbol.start_line))
    }

    /// Callers and callees of the one function named `name`.
    ///
    /// Production graphs call [`Self::call_path_for`]. This entry stays for
    /// tests that a shared display name does not merge two addresses.
    #[cfg(test)]
    ///
    /// Two functions that share the display name do not share this path. The
    /// chains stay empty until the caller picks one address with
    /// [`Self::call_path_for`]. A caller is a function that contains a call
    /// resolved to that address, or that passes the function by value
    /// (`any(name)`, `module::name`) when that use resolves to the same
    /// address. A different function with the same display name does not.
    pub fn textual_call_path(&self, name: &str) -> CallPath {
        let functions = self.functions_named(name);
        if let [only] = functions.as_slice() {
            return self.call_path_for(&self.symbols[*only].address);
        }
        CallPath {
            target: name.to_owned(),
            address: String::new(),
            chains: Vec::new(),
            callees: Vec::new(),
            truncated: false,
            definitions: functions.len(),
        }
    }

    /// Callers of the symbol at `address`, plus one more hop, and its direct
    /// callees. Edges are the calls that resolved to that address.
    pub fn call_path_for(&self, address: &str) -> CallPath {
        let Some(target_index) = self
            .symbols
            .iter()
            .position(|symbol| symbol.address == address && symbol.kind == "function")
        else {
            return CallPath {
                target: String::new(),
                address: address.to_owned(),
                chains: Vec::new(),
                callees: Vec::new(),
                truncated: false,
                definitions: 0,
            };
        };
        let name = self.symbols[target_index].name.clone();
        let definitions = self.functions_named(&name).len();
        let mut chains = Vec::new();
        let mut truncated = false;
        'callers: for (direct_count, caller_index) in
            self.caller_indexes(target_index).into_iter().enumerate()
        {
            if direct_count >= MAX_DIRECT {
                truncated = true;
                break;
            }
            if chains.len() >= MAX_CHAINS {
                truncated = true;
                break;
            }
            let grand_indexes = self.caller_indexes(caller_index);
            let target = &self.symbols[target_index];
            let caller = &self.symbols[caller_index];
            let grands: Vec<&Symbol> = grand_indexes
                .iter()
                .filter_map(|index| self.symbols.get(*index))
                .filter(|grand| !same_symbol(grand, caller))
                .take(MAX_GRAND)
                .collect();
            if grands.is_empty() {
                chains.push(chain(caller, &[], Some(target)));
                continue;
            }
            for grand in grands {
                if chains.len() >= MAX_CHAINS {
                    truncated = true;
                    break 'callers;
                }
                chains.push(chain(caller, &[grand], Some(target)));
            }
        }
        let callees = self.callee_sites(target_index);
        CallPath {
            target: name,
            address: address.to_owned(),
            chains,
            callees,
            truncated,
            definitions,
        }
    }

    fn functions_named(&self, name: &str) -> Vec<usize> {
        self.symbols
            .iter()
            .enumerate()
            .filter(|(_, symbol)| symbol.name == name && symbol.kind == "function")
            .map(|(index, _)| index)
            .collect()
    }

    /// Functions that call the symbol at `target_index`.
    ///
    /// Same-file edges come from that file's caller slice. Cross-file edges
    /// come from the tree model, and only when the call resolved to this
    /// symbol rather than to another function with the same display name.
    fn caller_indexes(&self, target_index: usize) -> Vec<usize> {
        let mut found = self.same_file_caller_indexes(target_index);
        for caller in self.cross_file_caller_indexes(target_index) {
            if !found.contains(&caller) {
                found.push(caller);
            }
        }
        found
    }

    fn same_file_caller_indexes(&self, target_index: usize) -> Vec<usize> {
        let Some((file_index, packed_id)) = self.origin.get(target_index).copied() else {
            return Vec::new();
        };
        let Some(file) = self.files.get(file_index as usize) else {
            return Vec::new();
        };
        let Some(range) = caller_range(&file.model, packed_id) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for packed in file.model.caller_ids[range].iter().copied() {
            let Some(index) = self.symbol_position(file_index, packed) else {
                continue;
            };
            if self
                .symbols
                .get(index)
                .is_some_and(|symbol| symbol.kind == "function")
            {
                found.push(index);
            }
        }
        found
    }

    fn cross_file_caller_indexes(&self, target_index: usize) -> Vec<usize> {
        let Some(target) = self.symbols.get(target_index) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for call in &self.tree.calls {
            if !call_targets_symbol(&call.target, target) {
                continue;
            }
            let Some(path) = self.tree.paths.get(call.path_index as usize) else {
                continue;
            };
            if path == &target.path {
                continue;
            }
            let Some(index) = self.symbols.iter().position(|symbol| {
                symbol.kind == "function" && symbol.path == *path && origin_is(&call.origin, symbol)
            }) else {
                continue;
            };
            if !found.contains(&index) {
                found.push(index);
            }
        }
        found
    }

    /// Kind of the edge from `from_id` to `to_id`.
    ///
    /// Both ids are symbol addresses (or the legacy `path:line:name` label).
    /// A value pass is [`CallEdgeKind::Value`] only when every recorded site
    /// between those two functions is a value pass. One direct call keeps the
    /// edge direct. A missing site stays direct.
    pub(crate) fn call_edge_kind(&self, from_id: &str, to_id: &str) -> CallEdgeKind {
        let Some(caller) = caller_symbol(self, from_id) else {
            return CallEdgeKind::Direct;
        };
        let Some(callee) = caller_symbol(self, to_id) else {
            return CallEdgeKind::Direct;
        };
        let mut saw_value = false;
        for call in &self.tree.calls {
            if !call_targets_symbol(&call.target, callee) {
                continue;
            }
            let Some(path) = self.tree.paths.get(call.path_index as usize) else {
                continue;
            };
            if path != &caller.path || !origin_is(&call.origin, caller) {
                continue;
            }
            if !call.value {
                return CallEdgeKind::Direct;
            }
            saw_value = true;
        }
        if saw_value {
            CallEdgeKind::Value
        } else {
            CallEdgeKind::Direct
        }
    }

    fn callee_sites(&self, origin_index: usize) -> Vec<CallSite> {
        let mut found = self.same_file_callee_indexes(origin_index);
        for callee in self.cross_file_callee_indexes(origin_index) {
            if !found.contains(&callee) {
                found.push(callee);
            }
        }
        found
            .into_iter()
            .filter_map(|index| self.symbols.get(index))
            .map(site_of)
            .collect()
    }

    fn same_file_callee_indexes(&self, origin_index: usize) -> Vec<usize> {
        let Some((file_index, packed_id)) = self.origin.get(origin_index).copied() else {
            return Vec::new();
        };
        let Some(file) = self.files.get(file_index as usize) else {
            return Vec::new();
        };
        let Some(range) = callee_range(&file.model, packed_id) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for packed in file.model.callee_ids[range].iter().copied() {
            let Some(index) = self.symbol_position(file_index, packed) else {
                continue;
            };
            if self
                .symbols
                .get(index)
                .is_some_and(|symbol| symbol.kind == "function")
            {
                found.push(index);
            }
        }
        found
    }

    fn cross_file_callee_indexes(&self, origin_index: usize) -> Vec<usize> {
        let Some(origin) = self.symbols.get(origin_index) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for call in &self.tree.calls {
            if call.target.is_empty() || !origin_is(&call.origin, origin) {
                continue;
            }
            let Some(path) = self.tree.paths.get(call.path_index as usize) else {
                continue;
            };
            if path != &origin.path {
                continue;
            }
            let Some(index) = self.symbols.iter().position(|symbol| {
                symbol.kind == "function" && call_targets_symbol(&call.target, symbol)
            }) else {
                continue;
            };
            if index != origin_index && !found.contains(&index) {
                found.push(index);
            }
        }
        found
    }

    fn symbol_position(&self, file_index: u32, packed_id: u32) -> Option<usize> {
        self.origin
            .iter()
            .position(|(file, packed)| *file == file_index && *packed == packed_id)
    }

    /// Resolve `name` at `column` on `line` using the same scope rule as a click.
    ///
    /// `column` is the name byte. None uses the last byte of the line.
    pub fn resolve_at_column<'a>(
        &'a self,
        name: &str,
        from_file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
    ) -> Option<Resolved<'a>> {
        if role == NameRole::Field {
            return self.resolve_fields(name, from_file);
        }
        if role == NameRole::Method {
            return self.resolve_method_call(name, from_file, line, column);
        }
        if let Some(file_index) = self.file_at.get(from_file).copied() {
            let packed = &self.files[file_index].model;
            if let Some(name_id) = string_id(packed, name) {
                let byte = byte_for(packed, line, column);
                let kept = resolve_kept(packed, name_id, byte, |symbol| kept_kind(symbol, role));
                if let Some(resolved) = self.finish_same_file(name, role, file_index, kept) {
                    return Some(resolved);
                }
            }
        }
        self.resolve_tree(name, role)
    }

    /// The function a method or call expression resolved to.
    ///
    /// An unknown receiver and a dynamic callee stay unresolved. They do not
    /// fall through to another function with the same display name.
    fn resolve_method_call<'a>(
        &'a self,
        name: &str,
        from_file: &str,
        line: Option<u32>,
        column: Option<u32>,
    ) -> Option<Resolved<'a>> {
        let file_index = self.file_at.get(from_file).copied()?;
        let packed = &self.files.get(file_index)?.model;
        let site_index = if column.is_some() {
            let byte = byte_for(packed, line, column);
            packed.sites.iter().position(|site| {
                site.ref_kind == reviewable_model::model::REF_CALL
                    && site.start <= byte
                    && byte < site.end
            })?
        } else {
            // A click records the line, not the column. One call of this name
            // on that line is the site. Two calls stay unresolved.
            let line_no = line?;
            let start = line_start(packed, line_no);
            let end = line_limit(packed, line_no);
            let name_id = string_id(packed, name)?;
            let mut hits = packed.sites.iter().enumerate().filter(|(_, site)| {
                site.ref_kind == reviewable_model::model::REF_CALL
                    && site.name == name_id
                    && site.start >= start
                    && site.start < end
            });
            let site_index = hits.next()?.0;
            if hits.next().is_some() {
                return None;
            }
            site_index
        };
        let resolved = reviewable_model::model::resolve_call_site(packed, site_index);
        if matches!(&resolved, reviewable_model::ResolvedId::Candidates(ids) if ids.is_empty()) {
            return self.cross_file_call(from_file, packed.sites[site_index].start);
        }
        self.finish_same_file(name, NameRole::Method, file_index, resolved)
    }

    fn cross_file_call<'a>(&'a self, from_file: &str, start: u32) -> Option<Resolved<'a>> {
        for call in &self.tree.calls {
            if call.start != start || call.target.is_empty() {
                continue;
            }
            let path = self.tree.paths.get(call.path_index as usize)?;
            if path != from_file {
                continue;
            }
            let symbol = self
                .symbols
                .iter()
                .find(|symbol| call_targets_symbol(&call.target, symbol))?;
            return Some(Resolved {
                best: symbol,
                alternatives: Vec::new(),
                unique: true,
            });
        }
        None
    }

    fn finish_same_file<'a>(
        &'a self,
        name: &str,
        role: NameRole,
        file_index: usize,
        kept: ResolvedId,
    ) -> Option<Resolved<'a>> {
        let unique = match &kept {
            ResolvedId::Unique(_) => true,
            ResolvedId::Candidates(ids) => ids.len() == 1,
        };
        let ids = match kept {
            ResolvedId::Unique(id) => vec![id],
            ResolvedId::Candidates(ids) if !ids.is_empty() => ids,
            ResolvedId::Candidates(_) => return None,
        };
        let best = self.symbol_in(file_index, ids[0])?;
        let mut alternatives: Vec<&Symbol> = ids
            .iter()
            .skip(1)
            .filter_map(|id| self.symbol_in(file_index, *id))
            .collect();
        alternatives.extend(self.other_defs(name, role, best));
        alternatives.truncate(8);
        Some(Resolved {
            best,
            alternatives,
            unique,
        })
    }

    fn resolve_fields<'a>(&'a self, name: &str, from_file: &str) -> Option<Resolved<'a>> {
        let mut same = Vec::new();
        let mut other = Vec::new();
        for (index, symbol) in self.symbols.iter().enumerate() {
            if symbol.name != name || symbol.kind != FIELD {
                continue;
            }
            if symbol.path == from_file {
                same.push(index);
            } else {
                other.push(index);
            }
        }
        if same.is_empty() && other.is_empty() {
            return None;
        }
        same.sort_by_key(|index| self.name_byte(*index));
        other.sort_by(|left, right| self.symbols[*left].path.cmp(&self.symbols[*right].path));
        if let Some(best_index) = same.first().copied() {
            let best = &self.symbols[best_index];
            let alternatives = same
                .into_iter()
                .skip(1)
                .chain(other)
                .take(8)
                .map(|index| &self.symbols[index])
                .collect();
            return Some(Resolved {
                best,
                alternatives,
                unique: true,
            });
        }
        let best = &self.symbols[other[0]];
        let alternatives = other
            .iter()
            .skip(1)
            .take(8)
            .map(|index| &self.symbols[*index])
            .collect();
        Some(Resolved {
            best,
            alternatives,
            unique: false,
        })
    }

    fn resolve_tree<'a>(&'a self, name: &str, role: NameRole) -> Option<Resolved<'a>> {
        let defs = self.tree_defs(name, role);
        if defs.is_empty() {
            return None;
        }
        let mut symbols = Vec::new();
        for def in defs {
            if let Some(symbol) = self.symbol_for_def(def) {
                symbols.push(symbol);
            }
        }
        let best = *symbols.first()?;
        let unique = symbols.len() == 1;
        let alternatives = symbols.into_iter().skip(1).take(8).collect();
        Some(Resolved {
            best,
            alternatives,
            unique,
        })
    }

    fn tree_defs(&self, name: &str, role: NameRole) -> Vec<&TreeDef> {
        self.tree
            .defs
            .iter()
            .filter(|def| def.name == name && tree_keeps(def.kind, role))
            .collect()
    }

    fn symbol_for_def(&self, def: &TreeDef) -> Option<&Symbol> {
        let path = self.tree.paths.get(def.path_index as usize)?;
        self.symbols
            .iter()
            .find(|symbol| symbol.path == *path && symbol.address.ends_with(def.symbol.as_str()))
    }

    fn other_defs<'a>(&'a self, name: &str, role: NameRole, best: &Symbol) -> Vec<&'a Symbol> {
        self.symbols
            .iter()
            .filter(|symbol| {
                symbol.name == name
                    && symbol.address != best.address
                    && display_keeps(symbol.kind.as_str(), role)
            })
            .take(8)
            .collect()
    }

    fn symbol_in(&self, file_index: usize, id: u32) -> Option<&Symbol> {
        let file_index = u32::try_from(file_index).unwrap_or(u32::MAX);
        let position = self
            .origin
            .iter()
            .position(|(file, packed)| *file == file_index && *packed == id)?;
        self.symbols.get(position)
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

    fn project(&mut self, scanned: crate::index_files::WorktreeIndex) {
        if scanned.truncated {
            self.truncated = true;
        }
        self.files_skipped = scanned.files_skipped;
        self.tree = scanned.tree;
        for file in scanned.files {
            if file.model.symbols.len() > MAX_SYMBOLS_PER_FILE {
                self.truncated = true;
            }
            let file_index = self.files.len();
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
                self.origin
                    .push((u32::try_from(file_index).unwrap_or(u32::MAX), id));
                self.symbols
                    .push(project_symbol(&file, &symbol, &name, address));
            }
            self.file_at.insert(file.path.clone(), file_index);
            self.files.push(file);
        }
        self.files_indexed = self.files.len();
        self.rebuild();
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
    index.project(index_worktree(root, cache));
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
        KIND_FN => "function",
        KIND_VAR => BINDING,
        KIND_IFACE => "interface",
        KIND_MOD => "module",
        other => reviewable_model::kind_name(other),
    }
}

fn kept_kind(symbol: &PackedSym, role: NameRole) -> bool {
    match role {
        NameRole::Value => symbol.kind != KIND_FIELD,
        NameRole::Method => symbol.kind == KIND_FN,
        NameRole::Field => symbol.kind == KIND_FIELD,
    }
}

fn tree_keeps(kind: u8, role: NameRole) -> bool {
    match role {
        NameRole::Field => kind == KIND_FIELD,
        NameRole::Method => kind == KIND_FN,
        NameRole::Value => kind != KIND_VAR && kind != KIND_FIELD,
    }
}

fn display_keeps(kind: &str, role: NameRole) -> bool {
    match role {
        NameRole::Field => kind == FIELD,
        NameRole::Method => kind == "function" || kind == FIELD,
        NameRole::Value => kind != FIELD,
    }
}

fn string_id(file: &PackedFile, name: &str) -> Option<u32> {
    file.strings
        .iter()
        .position(|item| item == name)
        .map(|index| u32::try_from(index).unwrap_or(NONE))
}

fn span_hit(spans: &[(u32, u32)], byte: u32) -> bool {
    spans
        .iter()
        .any(|(start, end)| *start <= byte && byte < *end)
}

fn line_start(file: &PackedFile, line: u32) -> u32 {
    let index = usize::try_from(line.saturating_sub(1)).unwrap_or(0);
    file.newlines.get(index).copied().unwrap_or(0)
}

fn line_limit(file: &PackedFile, line: u32) -> u32 {
    let index = usize::try_from(line.saturating_sub(1)).unwrap_or(0);
    file.newlines
        .get(index + 1)
        .copied()
        .unwrap_or(file.src_len)
}

fn byte_on_line(file: &PackedFile, line: u32, column: u32) -> u32 {
    let start = line_start(file, line);
    let end = line_limit(file, line);
    start
        .saturating_add(column)
        .min(end.saturating_sub(1).max(start))
}

fn byte_for(file: &PackedFile, line: Option<u32>, column: Option<u32>) -> u32 {
    let Some(line) = line else {
        return 0;
    };
    match column {
        Some(column) => byte_on_line(file, line, column),
        None => {
            let start = line_start(file, line);
            let end = line_limit(file, line);
            if end > start { end - 1 } else { start }
        }
    }
}

fn line_of_byte(file: &PackedFile, byte: u32) -> u32 {
    let index = file
        .newlines
        .partition_point(|start| *start <= byte)
        .saturating_sub(1);
    u32::try_from(index).unwrap_or(0).saturating_add(1)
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

const BINDING: &str = "binding";
const FIELD: &str = "field";

fn reference_address(symbol: &Symbol, body_start_offset: usize, body_end_offset: usize) -> String {
    let start = symbol
        .body_start
        .saturating_add(u32::try_from(body_start_offset).unwrap_or(0));
    let end = symbol
        .body_start
        .saturating_add(u32::try_from(body_end_offset).unwrap_or(0));
    Address::worktree(&symbol.path)
        .with_focus(Focus::Reference { start, end })
        .to_string()
}

pub fn line_note_address(commit: Option<&str>, path: &str, start: u32, end: u32) -> String {
    line_span_address(commit, path, start, end)
}

fn followed_by_call(bytes: &[u8], mut index: usize) -> bool {
    let mut spaces = 0;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() && spaces < 16 {
        index += 1;
        spaces += 1;
    }
    index < bytes.len() && bytes[index] == b'('
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

#[cfg(test)]
pub fn mentions_call(body: &str, name: &str) -> bool {
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
    {
        return false;
    }
    let bytes = body.as_bytes();
    let needle = name.as_bytes();
    if needle.len() > bytes.len() {
        return false;
    }
    let mut index = 0;
    while index + needle.len() <= bytes.len() {
        if &bytes[index..index + needle.len()] == needle {
            let before_ok = index == 0 || !is_ident_byte(bytes[index - 1]);
            if before_ok && followed_by_call(bytes, index + needle.len()) {
                return true;
            }
        }
        index += 1;
    }
    false
}

/// One call of `callee` inside a function body. The text is the call
/// (`self.show_cursor(`, `Type::show_cursor(`), not the callee's definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocatedCall {
    pub path: String,
    pub line: u32,
    pub start_col: usize,
    pub end_col: usize,
    pub text: String,
    pub callee: String,
    /// `reviewable://` reference address of this use.
    pub address: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CallSiteSpan {
    line: u32,
    start_col: usize,
    end_col: usize,
    text: String,
    byte_start: usize,
    byte_end: usize,
}

/// Calls of `callee` inside `symbol`, in source order.
pub fn call_sites_in(symbol: &Symbol, callee: &str) -> Vec<LocatedCall> {
    call_site_spans(&symbol.body, callee)
        .into_iter()
        .map(|span| LocatedCall {
            path: symbol.path.clone(),
            line: symbol.signature_end_line.saturating_add(span.line),
            start_col: span.start_col,
            end_col: span.end_col,
            text: span.text,
            callee: callee.to_owned(),
            address: reference_address(symbol, span.byte_start, span.byte_end),
        })
        .collect()
}

/// `from_id` is the caller and `to_id` is the callee.
///
/// Either id may be a `reviewable://` symbol address or the legacy
/// `path:line:name` label.
pub fn sites_for_edge(index: &SymbolIndex, from_id: &str, to_id: &str) -> Vec<LocatedCall> {
    let Some(caller) = caller_symbol(index, from_id) else {
        return Vec::new();
    };
    if let Some(callee) = caller_symbol(index, to_id) {
        return sites_between(index, caller, callee);
    }
    let Some(callee) = node_symbol_name(to_id) else {
        return Vec::new();
    };
    call_sites_in(caller, callee)
}

fn sites_between(index: &SymbolIndex, caller: &Symbol, callee: &Symbol) -> Vec<LocatedCall> {
    let Some(source) = source_of(index, &caller.path) else {
        return Vec::new();
    };
    let mut sites = Vec::new();
    for call in &index.tree.calls {
        if !call_targets_symbol(&call.target, callee) {
            continue;
        }
        let Some(path) = index.tree.paths.get(call.path_index as usize) else {
            continue;
        };
        if path != &caller.path || !origin_is(&call.origin, caller) {
            continue;
        }
        let Some(located) = located_call(source, caller, call.start, call.end, &callee.name) else {
            continue;
        };
        if !sites.iter().any(|site: &LocatedCall| {
            site.line == located.line && site.start_col == located.start_col
        }) {
            sites.push(located);
        }
    }
    sites
}

fn source_of<'a>(index: &'a SymbolIndex, path: &str) -> Option<&'a str> {
    let file_index = index.file_at.get(path).copied()?;
    Some(index.files.get(file_index)?.source.as_str())
}

fn located_call(
    source: &str,
    caller: &Symbol,
    name_start: u32,
    name_end: u32,
    callee: &str,
) -> Option<LocatedCall> {
    let name_at = usize::try_from(name_start).ok()?;
    let name_stop = usize::try_from(name_end).ok()?;
    if name_at > source.len() || name_stop > source.len() {
        return None;
    }
    let bytes = source.as_bytes();
    let start = qualifier_start(bytes, name_at);
    let end = call_paren_end(bytes, name_stop);
    let span = span_on_callee_line(source, start, end, name_at)?;
    Some(LocatedCall {
        path: caller.path.clone(),
        line: span.line.saturating_add(1),
        start_col: span.start_col,
        end_col: span.end_col,
        text: span.text,
        callee: callee.to_owned(),
        address: Address::worktree(&caller.path)
            .with_focus(Focus::Reference {
                start: u32::try_from(start).unwrap_or(name_start),
                end: u32::try_from(end).unwrap_or(name_end),
            })
            .to_string(),
    })
}

fn caller_symbol<'a>(index: &'a SymbolIndex, id: &str) -> Option<&'a Symbol> {
    if let Some(symbol) = index
        .symbols
        .iter()
        .find(|symbol| symbol.address == id && symbol.kind == "function")
    {
        return Some(symbol);
    }
    let (path, line, _) = parse_node_id(id)?;
    index.symbols.iter().find(|symbol| {
        symbol.path == path && symbol.start_line == line && symbol.kind == "function"
    })
}

/// Display name from a symbol address or a legacy `path:line:name` id.
pub fn node_symbol_name(id: &str) -> Option<&str> {
    if let Some(name) = address_symbol_name(id) {
        return Some(name);
    }
    parse_node_id(id).map(|(_, _, name)| name)
}

fn address_symbol_name(id: &str) -> Option<&str> {
    let fragment = id.split_once("#sym/")?.1;
    let last = fragment
        .rsplit_once('/')
        .map(|(_, last)| last)
        .unwrap_or(fragment);
    let name = last.split_once(':')?.1;
    let name = name.split_once('@').map(|(name, _)| name).unwrap_or(name);
    if name.is_empty() { None } else { Some(name) }
}

fn parse_node_id(id: &str) -> Option<(&str, u32, &str)> {
    let (rest, name) = id.rsplit_once(':')?;
    let (path, line) = rest.rsplit_once(':')?;
    let line = line.parse().ok()?;
    if path.is_empty() || name.is_empty() {
        return None;
    }
    Some((path, line, name))
}

fn call_site_spans(body: &str, callee: &str) -> Vec<CallSiteSpan> {
    if callee.is_empty()
        || !callee
            .chars()
            .all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
    {
        return Vec::new();
    }
    let bytes = body.as_bytes();
    let needle = callee.as_bytes();
    if needle.len() > bytes.len() {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let mut index = 0;
    while index + needle.len() <= bytes.len() {
        if &bytes[index..index + needle.len()] == needle {
            let before_ok = index == 0 || !is_ident_byte(bytes[index - 1]);
            if before_ok && followed_by_call(bytes, index + needle.len()) {
                let start = qualifier_start(bytes, index);
                let end = call_paren_end(bytes, index + needle.len());
                if let Some(span) = span_on_callee_line(body, start, end, index) {
                    spans.push(span);
                }
                index += needle.len();
                continue;
            }
        }
        index += 1;
    }
    spans
}

fn qualifier_start(bytes: &[u8], name_start: usize) -> usize {
    let mut start = name_start;
    loop {
        let mut cursor = start;
        while cursor > 0 && bytes[cursor - 1].is_ascii_whitespace() && bytes[cursor - 1] != b'\n' {
            cursor -= 1;
        }
        if cursor >= 2 && &bytes[cursor - 2..cursor] == b"::" {
            cursor -= 2;
        } else if cursor >= 1 && bytes[cursor - 1] == b'.' {
            cursor -= 1;
        } else {
            break;
        }
        while cursor > 0 && bytes[cursor - 1].is_ascii_whitespace() && bytes[cursor - 1] != b'\n' {
            cursor -= 1;
        }
        let ident_end = cursor;
        while cursor > 0 && is_ident_byte(bytes[cursor - 1]) {
            cursor -= 1;
        }
        if cursor == ident_end {
            break;
        }
        start = cursor;
    }
    start
}

fn call_paren_end(bytes: &[u8], mut index: usize) -> usize {
    let mut spaces = 0;
    while index < bytes.len()
        && bytes[index].is_ascii_whitespace()
        && bytes[index] != b'\n'
        && spaces < 16
    {
        index += 1;
        spaces += 1;
    }
    if index < bytes.len() && bytes[index] == b'(' {
        index + 1
    } else {
        index
    }
}

fn span_on_callee_line(
    body: &str,
    start: usize,
    end: usize,
    name_at: usize,
) -> Option<CallSiteSpan> {
    let (line, line_start) = line_at_byte(body, name_at)?;
    let line_end = next_line_byte(body, line_start);
    let start = start.max(line_start).min(line_end);
    let end = end.max(start).min(line_end);
    if !body.is_char_boundary(start)
        || !body.is_char_boundary(end)
        || !body.is_char_boundary(line_start)
    {
        return None;
    }
    Some(CallSiteSpan {
        line,
        start_col: body[line_start..start].chars().count(),
        end_col: body[line_start..end].chars().count(),
        text: body[start..end].to_owned(),
        byte_start: start,
        byte_end: end,
    })
}

fn line_at_byte(text: &str, byte: usize) -> Option<(u32, usize)> {
    if byte > text.len() {
        return None;
    }
    let mut line = 0u32;
    let mut start = 0usize;
    for (index, ch) in text.char_indices() {
        if index >= byte {
            break;
        }
        if ch == '\n' {
            line = line.saturating_add(1);
            start = index + 1;
        }
    }
    Some((line, start))
}

fn next_line_byte(text: &str, line_start: usize) -> usize {
    text[line_start..]
        .find('\n')
        .map(|index| line_start + index)
        .unwrap_or(text.len())
}

fn chain(caller: &Symbol, grands: &[&Symbol], target: Option<&Symbol>) -> Vec<CallSite> {
    let mut sites = Vec::new();
    for grand in grands {
        sites.push(site_of(grand));
    }
    sites.push(site_of(caller));
    if let Some(target) = target {
        sites.push(site_of(target));
    }
    sites
}

fn site_of(symbol: &Symbol) -> CallSite {
    CallSite {
        name: symbol.name.clone(),
        path: symbol.path.clone(),
        line: symbol.start_line,
        address: symbol.address.clone(),
    }
}

fn caller_range(file: &PackedFile, packed_id: u32) -> Option<std::ops::Range<usize>> {
    packed_range(&file.caller_range, &file.caller_ids, packed_id)
}

fn callee_range(file: &PackedFile, packed_id: u32) -> Option<std::ops::Range<usize>> {
    packed_range(&file.callee_range, &file.callee_ids, packed_id)
}

fn packed_range(ranges: &[u32], ids: &[u32], packed_id: u32) -> Option<std::ops::Range<usize>> {
    let slot = usize::try_from(packed_id).ok()?.checked_mul(2)?;
    let start = usize::try_from(*ranges.get(slot)?).ok()?;
    let end = usize::try_from(*ranges.get(slot + 1)?).ok()?;
    if start <= end && end <= ids.len() {
        Some(start..end)
    } else {
        None
    }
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::SystemTime;

    use super::MAX_FILE_BYTES;
    use super::NameRole;
    use super::index_repo;
    use super::index_repo_cached;
    use super::mentions_call;

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir() -> TempDir {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("reviewable-sym-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    #[test]
    fn call_mentions_are_textual() {
        assert!(mentions_call("target();", "target"));
        assert!(mentions_call("foo.target();", "target"));
        assert!(mentions_call("target\n(\n", "target"));
        assert!(mentions_call("self.poll_highlight(ctx);", "poll_highlight"));
        assert!(mentions_call("Type::show_diff(ui);", "show_diff"));
        assert!(mentions_call("foo.show_diff(ui);", "show_diff"));
        assert!(!mentions_call("target_name();", "target"));
        assert!(!mentions_call("my_target();", "target"));
        assert!(!mentions_call("Target();", "target"));
        assert!(!mentions_call("let target = 1;", "target"));
        assert!(!mentions_call(
            "self.poll_highlight_wait = None;",
            "poll_highlight"
        ));
    }

    #[test]
    fn edge_sites_are_calls_in_source_order_not_the_definition() {
        let temp = temp_dir();
        fs::write(
            temp.0.join("ui.rs"),
            "\
struct Type;
impl Type {
    fn show_cursor() {}
    fn caller() {
        self.show_cursor(1);
        Type::show_cursor(2);
    }
}
",
        )
        .unwrap();
        let index = index_repo(&temp.0);
        let caller = index
            .symbols
            .iter()
            .find(|symbol| symbol.name == "caller")
            .unwrap();
        let definition = index
            .symbols
            .iter()
            .find(|symbol| symbol.name == "show_cursor")
            .unwrap();
        let from = format!("{}:{}:caller", caller.path, caller.start_line);
        let to = format!("{}:{}:show_cursor", definition.path, definition.start_line);
        let sites = super::sites_for_edge(&index, &from, &to);
        assert_eq!(
            sites
                .iter()
                .map(|site| site.text.as_str())
                .collect::<Vec<_>>(),
            vec!["self.show_cursor(", "Type::show_cursor("]
        );
        assert!(sites.iter().all(|site| site.line != definition.start_line));
        assert!(sites.iter().all(|site| site.path == caller.path));
    }

    #[test]
    fn method_and_qualified_calls_are_callers() {
        let temp = temp_dir();
        fs::write(
            temp.0.join("ui.rs"),
            "\
struct Painter;
impl Painter {
    fn poll_highlight(&mut self) {}
    fn logic(&mut self) {
        self.poll_highlight(ctx);
    }
}
struct Type;
impl Type {
    fn show_diff() {}
}
fn typed() {
    Type::show_diff(ui);
}
fn field() {
    foo.show_diff(ui);
}
fn show_diff() {}
fn lonely() {}
",
        )
        .unwrap();
        let index = index_repo(&temp.0);
        let poll = symbol(&index, "poll_highlight", "ui.rs");
        let logic = symbol(&index, "logic", "ui.rs");
        let path = index.call_path_for(&poll.address);
        assert!(
            path.chains
                .iter()
                .any(|chain| { chain_has(chain, logic) && chain_ends(chain, poll) })
        );
        let method = index
            .symbols
            .iter()
            .find(|item| {
                item.name == "show_diff"
                    && item.path == "ui.rs"
                    && item.address.contains("/impl:Type@")
            })
            .expect("Type::show_diff");
        let free = index
            .symbols
            .iter()
            .find(|item| {
                item.name == "show_diff"
                    && item.path == "ui.rs"
                    && item.kind == "function"
                    && !item.address.contains("/impl:")
            })
            .expect("free show_diff");
        assert_ne!(method.address, free.address);
        let typed = symbol(&index, "typed", "ui.rs");
        let field = symbol(&index, "field", "ui.rs");
        let show = index.call_path_for(&method.address);
        assert!(
            show.chains
                .iter()
                .any(|chain| chain_has(chain, typed) && chain_ends(chain, method)),
            "Type::show_diff resolves to the method, got {show:?}"
        );
        assert!(
            show.chains
                .iter()
                .all(|chain| !chain_has(chain, field) && !chain_ends(chain, free)),
            "foo.show_diff is an unknown receiver and is not the free function, got {show:?}"
        );
        let free_path = index.call_path_for(&free.address);
        assert!(
            free_path
                .chains
                .iter()
                .all(|chain| !chain_has(chain, field) && !chain_has(chain, typed)),
            "the free function does not take the method's callers, got {free_path:?}"
        );
        assert!(index.textual_call_path("lonely").chains.is_empty());
    }

    #[test]
    fn self_call_in_another_impl_of_the_same_type_resolves_to_that_method() {
        let temp = temp_dir();
        fs::create_dir_all(temp.0.join("src")).unwrap();
        let source = "\
struct ReviewApp;
impl super::ReviewApp {
    fn poll_index(&mut self) {}
    fn poll_highlight(&mut self) {}
}
impl eframe::App for super::ReviewApp {
    fn logic(&mut self) {
        self.poll_index(ctx);
        self.poll_highlight(ctx);
    }
}
fn show() {}
fn foreign() {
    something.show();
}
";
        fs::write(temp.0.join("src/app.rs"), source).unwrap();
        let index = index_repo(&temp.0);
        let path = "src/app.rs";
        let poll = symbol(&index, "poll_index", path);
        let highlight = symbol(&index, "poll_highlight", path);
        let free = symbol(&index, "show", path);
        let call = "        self.poll_index(ctx);";
        let call_line = line_of(source, call);
        let resolved = index
            .resolve_at_byte("poll_index", path, call_line, field_col(call, "poll_index"))
            .expect("self.poll_index( in this impl resolves");
        assert!(resolved.unique);
        assert_eq!(resolved.best.address, poll.address);
        assert_eq!(resolved.best.start_line, poll.start_line);
        let other = "        self.poll_highlight(ctx);";
        let other_hit = index
            .resolve_at_byte(
                "poll_highlight",
                path,
                line_of(source, other),
                field_col(other, "poll_highlight"),
            )
            .expect("self.poll_highlight( resolves to that method");
        assert!(other_hit.unique);
        assert_eq!(other_hit.best.address, highlight.address);
        let show_line_text = "    something.show();";
        let show_hit = index.resolve_at_byte(
            "show",
            path,
            line_of(source, show_line_text),
            field_col(show_line_text, "show"),
        );
        let bound = show_hit
            .filter(|hit| hit.unique)
            .map(|hit| hit.best.address.clone());
        assert!(
            bound.is_none(),
            "something.show() must not bind to the free function {}, got {bound:?}",
            free.address
        );
    }

    #[test]
    fn method_call_past_the_stored_body_in_another_module_is_a_caller() {
        let temp = temp_dir();
        fs::create_dir_all(temp.0.join("src/ui")).unwrap();
        fs::write(
            temp.0.join("src/engine.rs"),
            "\
struct Session;
impl Session {
    fn apply(&mut self) {}
}
fn lonely() {}
",
        )
        .unwrap();
        let mut panel = String::from(
            "\
struct Session;
impl Session {
    fn paint(&mut self) {
",
        );
        let pad = "        // keep this method call outside the stored body prefix\n";
        while panel.len() < 12_000 {
            panel.push_str(pad);
        }
        panel.push_str(
            "\
        self.apply();
    }
}
",
        );
        assert!(
            !panel[..8 * 1024].contains("self.apply("),
            "the fixture must place the call past the stored body prefix"
        );
        fs::write(temp.0.join("src/ui/panel.rs"), panel).unwrap();
        let index = index_repo_cached(&temp.0, None);
        let apply = symbol(&index, "apply", "src/engine.rs");
        let paint = symbol(&index, "paint", "src/ui/panel.rs");
        let path = index.textual_call_path("apply");
        assert!(
            path.chains.iter().any(|chain| {
                chain.iter().any(|site| {
                    site.name == "paint"
                        && site.path == "src/ui/panel.rs"
                        && site.line == paint.start_line
                        && site.address == paint.address
                }) && chain.last().is_some_and(|site| {
                    site.name == "apply"
                        && site.path == "src/engine.rs"
                        && site.line == apply.start_line
                        && site.address == apply.address
                })
            }),
            "paint should call engine apply, got {path:?}"
        );
        let sites = super::sites_for_edge(&index, &paint.address, &apply.address);
        assert!(
            sites.iter().any(|site| {
                site.text == "self.apply("
                    && site.path == "src/ui/panel.rs"
                    && site.callee == "apply"
                    && site
                        .address
                        .starts_with("reviewable://worktree/src/ui/panel.rs#ref@b")
            }),
            "the method call itself should be the edge, got {sites:?}"
        );
        assert!(
            index.textual_call_path("lonely").chains.is_empty(),
            "a function with no callers stays an empty list"
        );
    }

    #[test]
    fn same_display_name_does_not_hide_or_steal_a_caller() {
        let temp = temp_dir();
        fs::create_dir_all(temp.0.join("src/ui")).unwrap();
        fs::write(
            temp.0.join("src/engine.rs"),
            "\
struct Session;
impl Session {
    fn apply(&mut self) {}
    fn paint(&mut self) {
        self.apply();
    }
}
",
        )
        .unwrap();
        fs::write(
            temp.0.join("src/other.rs"),
            "\
fn apply() {}
fn noise() {
    apply();
}
",
        )
        .unwrap();
        let index = index_repo_cached(&temp.0, None);
        let engine = symbol(&index, "apply", "src/engine.rs");
        let other = symbol(&index, "apply", "src/other.rs");
        let paint = symbol(&index, "paint", "src/engine.rs");
        let noise = symbol(&index, "noise", "src/other.rs");
        assert_ne!(engine.address, other.address);
        let engine_path = index.call_path_for(&engine.address);
        let other_path = index.call_path_for(&other.address);
        assert_ne!(engine_path.address, other_path.address);
        assert!(
            engine_path
                .chains
                .iter()
                .any(|chain| chain_has(chain, paint) && chain_ends(chain, engine)),
            "paint's method call is a caller of the engine function, got {engine_path:?}"
        );
        assert!(
            other_path
                .chains
                .iter()
                .any(|chain| chain_has(chain, noise) && chain_ends(chain, other)),
            "noise stays a caller of the other function, got {other_path:?}"
        );
        assert!(
            engine_path
                .chains
                .iter()
                .all(|chain| !chain_has(chain, noise)),
            "noise is not a caller of the engine apply, got {engine_path:?}"
        );
        assert!(
            other_path
                .chains
                .iter()
                .all(|chain| !chain_has(chain, paint)),
            "paint is not a caller of the other apply, got {other_path:?}"
        );
        assert!(
            index.textual_call_path("apply").chains.is_empty(),
            "a name request must not mix the two functions into one graph"
        );
    }

    #[test]
    fn function_passed_by_value_lists_the_enclosing_caller() {
        let temp = temp_dir();
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::write(
            temp.0.join("src/diff.rs"),
            "\
fn parse_unified(diff: &str) -> bool {
    let binary = diff.lines().any(git_binary_marker);
    let _mapped = diff.lines().map(normalize);
    let _kept = diff.lines().filter(keep_line);
    emit(on_binary);
    let _qualified = diff.lines().any(checks::marker);
    binary
}
fn direct(diff: &str) -> bool {
    git_binary_marker(diff)
}
fn git_binary_marker(line: &str) -> bool {
    false
}
fn normalize(line: &str) -> &str {
    line
}
fn keep_line(line: &str) -> bool {
    true
}
fn on_binary(line: &str) {}
fn emit(callback: fn(&str)) {}
mod checks {
    pub fn marker(line: &str) -> bool {
        false
    }
}
fn marker(line: &str) -> bool {
    true
}
fn shadowed() {
    let git_binary_marker = 1;
    let _ = items.any(git_binary_marker);
}
mod left {
    fn shared() {}
    fn parse() {
        list.any(shared);
    }
}
mod right {
    fn shared() {}
}
",
        )
        .unwrap();
        fs::write(
            temp.0.join("src/other.rs"),
            "\
fn git_binary_marker(line: &str) -> bool {
    false
}
fn normalize(line: &str) -> &str {
    line
}
fn keep_line(line: &str) -> bool {
    false
}
fn on_binary(line: &str) {}
fn marker(line: &str) -> bool {
    false
}
fn shared() {}
fn elsewhere() {
    git_binary_marker(\"\");
}
",
        )
        .unwrap();
        let index = index_repo_cached(&temp.0, None);
        let parse = function_named(&index, "parse_unified", "src/diff.rs", None);
        let direct = function_named(&index, "direct", "src/diff.rs", None);
        let shadowed = function_named(&index, "shadowed", "src/diff.rs", None);
        let marker = function_named(&index, "git_binary_marker", "src/diff.rs", None);
        let other_marker = function_named(&index, "git_binary_marker", "src/other.rs", None);
        let elsewhere = function_named(&index, "elsewhere", "src/other.rs", None);
        assert_ne!(marker.address, other_marker.address);
        assert!(
            index
                .textual_call_path("git_binary_marker")
                .chains
                .is_empty(),
            "two functions named git_binary_marker do not share one graph"
        );
        let path = index.call_path_for(&marker.address);
        assert!(
            path.chains
                .iter()
                .any(|chain| chain_has(chain, parse) && chain_ends(chain, marker)),
            "parse_unified passes git_binary_marker by value, got {path:?}"
        );
        assert!(
            path.chains
                .iter()
                .any(|chain| chain_has(chain, direct) && chain_ends(chain, marker)),
            "a direct call still lists its caller, got {path:?}"
        );
        assert!(
            path.chains.iter().all(|chain| {
                !chain_has(chain, elsewhere)
                    && !chain_ends(chain, other_marker)
                    && !chain_has(chain, shadowed)
            }),
            "a same-named function does not take the edge, got {path:?}"
        );
        let other_path = index.call_path_for(&other_marker.address);
        assert!(
            other_path
                .chains
                .iter()
                .any(|chain| chain_has(chain, elsewhere) && chain_ends(chain, other_marker)),
            "the other file's direct call stays on that file's function, got {other_path:?}"
        );
        assert!(
            other_path
                .chains
                .iter()
                .all(|chain| !chain_has(chain, parse) && !chain_has(chain, direct)),
            "the other git_binary_marker does not take this file's callers, got {other_path:?}"
        );
        let passed = super::sites_for_edge(&index, &parse.address, &marker.address);
        assert!(
            passed.iter().any(|site| {
                site.text == "git_binary_marker"
                    && site.path == parse.path
                    && site.callee == "git_binary_marker"
            }),
            "the value pass is the edge, got {passed:?}"
        );
        let called = super::sites_for_edge(&index, &direct.address, &marker.address);
        assert!(
            called
                .iter()
                .any(|site| site.text == "git_binary_marker(" && site.path == direct.path),
            "the direct call is still an edge, got {called:?}"
        );
        for (name, label) in [
            ("normalize", "map"),
            ("keep_line", "filter"),
            ("on_binary", "callback"),
        ] {
            let target = function_named(&index, name, "src/diff.rs", None);
            let other = function_named(&index, name, "src/other.rs", None);
            assert_ne!(target.address, other.address);
            let path = index.call_path_for(&target.address);
            assert!(
                path.chains
                    .iter()
                    .any(|chain| chain_has(chain, parse) && chain_ends(chain, target)),
                "{label} should list parse_unified, got {path:?}"
            );
            assert!(
                path.chains.iter().all(|chain| !chain_ends(chain, other)),
                "{label} must not attach parse_unified to the other file, got {path:?}"
            );
            assert!(
                index
                    .call_path_for(&other.address)
                    .chains
                    .iter()
                    .all(|chain| !chain_has(chain, parse)),
                "{label} must not attach parse_unified to the other address"
            );
        }
        let checks = function_named(&index, "marker", "src/diff.rs", Some("checks"));
        let root_marker = function_named(&index, "marker", "src/diff.rs", None);
        let far_marker = function_named(&index, "marker", "src/other.rs", None);
        assert_ne!(checks.address, root_marker.address);
        assert_ne!(checks.address, far_marker.address);
        let qualified = index.call_path_for(&checks.address);
        assert!(
            qualified
                .chains
                .iter()
                .any(|chain| chain_has(chain, parse) && chain_ends(chain, checks)),
            "checks::marker is the qualified value, got {qualified:?}"
        );
        assert!(
            index
                .call_path_for(&root_marker.address)
                .chains
                .iter()
                .all(|chain| !chain_has(chain, parse))
                && index
                    .call_path_for(&far_marker.address)
                    .chains
                    .iter()
                    .all(|chain| !chain_has(chain, parse)),
            "the qualified path does not attach to another marker, got {qualified:?}"
        );
        let left_parse = function_named(&index, "parse", "src/diff.rs", Some("left"));
        let left_shared = function_named(&index, "shared", "src/diff.rs", Some("left"));
        let right_shared = function_named(&index, "shared", "src/diff.rs", Some("right"));
        let other_shared = function_named(&index, "shared", "src/other.rs", None);
        assert_ne!(left_shared.address, right_shared.address);
        let shared = index.call_path_for(&left_shared.address);
        assert!(
            shared
                .chains
                .iter()
                .any(|chain| { chain_has(chain, left_parse) && chain_ends(chain, left_shared) }),
            "left::parse passes left::shared, got {shared:?}"
        );
        assert!(
            index
                .call_path_for(&right_shared.address)
                .chains
                .iter()
                .all(|chain| !chain_has(chain, left_parse))
                && index
                    .call_path_for(&other_shared.address)
                    .chains
                    .iter()
                    .all(|chain| !chain_has(chain, left_parse)),
            "left::parse does not attach to another shared, got {shared:?}"
        );
    }

    #[test]
    fn value_pass_and_direct_call_keep_different_edge_kinds() {
        let temp = temp_dir();
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::write(
            temp.0.join("src/diff.rs"),
            "\
fn parse_unified(diff: &str) -> bool {
    diff.lines().any(git_binary_marker)
}
fn direct(diff: &str) -> bool {
    git_binary_marker(diff)
}
fn git_binary_marker(line: &str) -> bool {
    false
}
",
        )
        .unwrap();
        fs::write(
            temp.0.join("src/other.rs"),
            "\
fn git_binary_marker(line: &str) -> bool {
    false
}
fn elsewhere() {
    git_binary_marker(\"\");
}
",
        )
        .unwrap();
        let index = index_repo_cached(&temp.0, None);
        let parse = function_named(&index, "parse_unified", "src/diff.rs", None);
        let direct = function_named(&index, "direct", "src/diff.rs", None);
        let marker = function_named(&index, "git_binary_marker", "src/diff.rs", None);
        let other = function_named(&index, "git_binary_marker", "src/other.rs", None);
        let elsewhere = function_named(&index, "elsewhere", "src/other.rs", None);
        assert_ne!(marker.address, other.address);
        assert!(
            index
                .textual_call_path("git_binary_marker")
                .chains
                .is_empty(),
            "two functions named git_binary_marker do not share one graph"
        );
        let here = crate::graph::diagram(&index.call_path_for(&marker.address), &index);
        let there = crate::graph::diagram(&index.call_path_for(&other.address), &index);
        let kind = |drawn: &crate::graph::Diagram, from: &super::Symbol, to: &super::Symbol| {
            drawn
                .edges
                .iter()
                .find(|edge| edge.from == from.address && edge.to == to.address)
                .map(|edge| edge.kind)
        };
        assert_eq!(
            kind(&here, parse, marker),
            Some(super::CallEdgeKind::Value),
            "any(git_binary_marker) is a value edge, got {:?}",
            here.edges
        );
        assert_eq!(
            kind(&here, direct, marker),
            Some(super::CallEdgeKind::Direct),
            "git_binary_marker() stays a direct edge, got {:?}",
            here.edges
        );
        assert_eq!(
            kind(&there, elsewhere, other),
            Some(super::CallEdgeKind::Direct),
            "the other git_binary_marker keeps its direct call, got {:?}",
            there.edges
        );
        assert!(
            kind(&here, parse, other).is_none() && kind(&there, elsewhere, marker).is_none(),
            "same display names do not swap edge kinds, got {:?} {:?}",
            here.edges,
            there.edges
        );
    }

    fn function_named<'a>(
        index: &'a super::SymbolIndex,
        name: &str,
        path: &str,
        enclosing: Option<&str>,
    ) -> &'a super::Symbol {
        index
            .symbols
            .iter()
            .find(|symbol| {
                symbol.kind == "function"
                    && symbol.name == name
                    && symbol.path == path
                    && symbol.enclosing.as_deref() == enclosing
            })
            .unwrap_or_else(|| panic!("missing function {name} in {path} enclosing {enclosing:?}"))
    }

    fn symbol<'a>(index: &'a super::SymbolIndex, name: &str, path: &str) -> &'a super::Symbol {
        index
            .symbols
            .iter()
            .find(|item| item.name == name && item.path == path && item.kind == "function")
            .unwrap_or_else(|| panic!("missing function {name} in {path}"))
    }

    fn chain_has(chain: &[super::CallSite], symbol: &super::Symbol) -> bool {
        chain.iter().any(|site| {
            site.name == symbol.name
                && site.path == symbol.path
                && site.line == symbol.start_line
                && site.address == symbol.address
        })
    }

    fn chain_ends(chain: &[super::CallSite], symbol: &super::Symbol) -> bool {
        chain.last().is_some_and(|site| {
            site.name == symbol.name
                && site.path == symbol.path
                && site.line == symbol.start_line
                && site.address == symbol.address
        })
    }

    #[test]
    fn local_let_is_not_a_toolbar_target_and_beats_a_far_function() {
        let temp = temp_dir();
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::write(temp.0.join("src/far.rs"), "fn message() {}\n").unwrap();
        fs::write(
            temp.0.join("src/near.rs"),
            "\
fn demo(name: &str) {
    let message = 1;
    for item in [1, 2] {
        let _ = message;
        let _ = item;
        let _ = name;
    }
    let _ = greet();
}
fn greet() {}
const FLAG: i32 = 1;
",
        )
        .unwrap();
        fs::write(
            temp.0.join("app.py"),
            "\
def greet(name):
    value = name
    return value
",
        )
        .unwrap();
        fs::write(
            temp.0.join("web.js"),
            "\
function greet(name) {
  const value = name;
  return value;
}
const FLAG = 1;
",
        )
        .unwrap();
        fs::write(
            temp.0.join("web.ts"),
            "\
function greet(name: string): number {
  const value = 1;
  return value;
}
",
        )
        .unwrap();
        let index = index_repo(&temp.0);
        assert!(!index.shows_toolbar("message", "src/near.rs", Some(4), None, NameRole::Value));
        assert!(index.shows_toolbar("greet", "src/near.rs", Some(8), None, NameRole::Value));
        assert!(index.shows_toolbar("FLAG", "src/near.rs", Some(11), None, NameRole::Value));
        let resolved = index.resolve_at("message", "src/near.rs", Some(4)).unwrap();
        assert_eq!(resolved.best.kind, "binding");
        assert_eq!(resolved.best.path, "src/near.rs");
        assert!(
            resolved
                .alternatives
                .iter()
                .any(|symbol| symbol.kind == "function" && symbol.path == "src/far.rs")
        );
        assert_eq!(
            index
                .resolve_at("name", "src/near.rs", Some(6))
                .unwrap()
                .best
                .kind,
            "binding"
        );
        assert_eq!(
            index
                .resolve_at("item", "src/near.rs", Some(5))
                .unwrap()
                .best
                .kind,
            "binding"
        );
        let item = index.resolve_at("item", "src/near.rs", Some(5)).unwrap();
        assert_eq!(item.best.start_line, 3);
        assert!(item.best.end_line < 8);
        assert_eq!(
            index
                .resolve_at("item", "src/near.rs", Some(8))
                .unwrap()
                .best
                .path,
            "src/near.rs"
        );
        assert_eq!(
            index
                .resolve_at("value", "app.py", Some(3))
                .unwrap()
                .best
                .kind,
            "binding"
        );
        assert_eq!(
            index
                .resolve_at("name", "app.py", Some(3))
                .unwrap()
                .best
                .kind,
            "binding"
        );
        assert!(index.shows_toolbar("greet", "web.js", Some(2), None, NameRole::Value));
        assert!(!index.shows_toolbar("value", "web.js", Some(3), None, NameRole::Value));
        assert!(index.shows_toolbar("FLAG", "web.js", Some(5), None, NameRole::Value));
        assert_eq!(
            index
                .resolve_at("name", "web.ts", Some(3))
                .unwrap()
                .best
                .kind,
            "binding"
        );
        assert!(!index.shows_toolbar("value", "web.ts", Some(3), None, NameRole::Value));
    }

    #[test]
    fn indexes_rust_python_and_typescript_and_builds_a_call_path() {
        let temp = temp_dir();
        fs::write(
            temp.0.join("lib.rs"),
            "\
struct Greeter;
impl Greeter {
    fn hello(&self) {}
}
fn mid() { caller(); }
fn caller() { target(); }
fn target() {}
",
        )
        .unwrap();
        fs::write(temp.0.join("app.py"), "def greet(name):\n    return name\n").unwrap();
        fs::write(
            temp.0.join("web.ts"),
            "interface Item { id: number }\nfunction load(item: Item) { return item; }\nconst arrow = () => 1;\n",
        )
        .unwrap();
        let index = index_repo(&temp.0);
        let greeter = index.resolve("Greeter", "lib.rs").unwrap();
        assert_eq!(greeter.best.kind, "struct");
        let hello = index.resolve("hello", "lib.rs").unwrap();
        assert_eq!(hello.best.kind, "function");
        assert_eq!(hello.best.enclosing.as_deref(), Some("Greeter"));
        assert!(hello.best.signature.contains("fn hello"));
        assert!(index.resolve("greet", "app.py").is_some());
        assert_eq!(
            index.resolve("Item", "web.ts").unwrap().best.kind,
            "interface"
        );
        assert_eq!(
            index.resolve("load", "web.ts").unwrap().best.kind,
            "function"
        );
        assert_eq!(
            index.resolve("arrow", "web.ts").unwrap().best.kind,
            "function"
        );

        let path = index.textual_call_path("target");
        assert!(path.chains.iter().any(|chain| {
            chain
                .iter()
                .map(|site| site.name.as_str())
                .collect::<Vec<_>>()
                == ["mid", "caller", "target"]
        }));
        let enclosing = index
            .enclosing_function("lib.rs", hello.best.start_line)
            .unwrap();
        assert_eq!(enclosing.name, "hello");
    }

    #[test]
    fn nearest_definition_prefers_the_closer_file_and_skips_build_dirs() {
        let temp = temp_dir();
        fs::create_dir_all(temp.0.join("src/near")).unwrap();
        fs::create_dir_all(temp.0.join("src/far")).unwrap();
        fs::create_dir_all(temp.0.join("target")).unwrap();
        fs::write(temp.0.join("src/near/a.rs"), "fn foo() {}\n").unwrap();
        fs::write(temp.0.join("src/far/b.rs"), "fn foo() {}\n").unwrap();
        fs::write(temp.0.join("target/skip.rs"), "fn hidden_build_fn() {}\n").unwrap();
        let big = temp.0.join("src/big.rs");
        fs::write(
            &big,
            vec![b'a'; usize::try_from(MAX_FILE_BYTES).unwrap() + 8],
        )
        .unwrap();
        let index = index_repo(&temp.0);
        let resolved = index.resolve("foo", "src/near/c.rs").unwrap();
        assert!(
            !resolved.unique,
            "two functions that only share a name are not one jump target"
        );
        let mut paths = vec![resolved.best.path.as_str()];
        paths.extend(
            resolved
                .alternatives
                .iter()
                .map(|symbol| symbol.path.as_str()),
        );
        assert!(paths.contains(&"src/near/a.rs"), "{paths:?}");
        assert!(paths.contains(&"src/far/b.rs"), "{paths:?}");
        let near = index
            .symbols
            .iter()
            .find(|symbol| symbol.path == "src/near/a.rs" && symbol.name == "foo")
            .unwrap();
        let far = index
            .symbols
            .iter()
            .find(|symbol| symbol.path == "src/far/b.rs" && symbol.name == "foo")
            .unwrap();
        assert_ne!(near.address, far.address);
        assert!(
            near.address
                .starts_with("reviewable://worktree/src/near/a.rs#sym/fn:foo@")
        );
        assert!(
            far.address
                .starts_with("reviewable://worktree/src/far/b.rs#sym/fn:foo@")
        );
        assert!(index.resolve("hidden_build_fn", "").is_none());
        assert!(
            !index
                .symbols
                .iter()
                .any(|symbol| symbol.path == "src/big.rs")
        );
        assert!(index.files_skipped >= 1);
    }

    #[test]
    fn pub_super_fn_is_callable_after_an_earlier_file_fills_the_cap() {
        let temp = temp_dir();
        let mut filler = String::from("fn filler() {\n");
        for index in 0..2_100 {
            filler.push_str(&format!("    let v{index} = {index};\n"));
        }
        filler.push_str("}\n");
        fs::write(temp.0.join("a_fill.rs"), filler).unwrap();
        fs::write(temp.0.join("m_other.rs"), "fn ease_to_line() {}\n").unwrap();
        fs::write(
            temp.0.join("z_call.rs"),
            "\
pub(super) fn scroll_code() {
    ease_to_line(ui, line, range.start, rows);
}
pub(super) fn ease_to_line(ui: u32, line: u32, first_row: usize, rows: usize) {}
pub(crate) fn crate_fn() {}
pub(in crate::ui) fn in_path() {}
fn private_fn() {}
fn outer() {
    fn nested() {
        ease_to_line(ui, line, range.start, rows);
    }
    let message = 1;
    let _ = message;
}
struct Unit;
impl Unit {
    pub(super) fn method(&self) {}
}
trait Task {
    fn work(&self);
}
",
        )
        .unwrap();
        let index = index_repo(&temp.0);
        let find = |name: &str, path: &str| {
            index
                .symbols
                .iter()
                .find(|symbol| symbol.name == name && symbol.path == path)
                .unwrap_or_else(|| panic!("missing {name} in {path}"))
        };
        let ease = find("ease_to_line", "z_call.rs");
        let scroll = find("scroll_code", "z_call.rs");
        let call_line = scroll.start_line + 1;
        assert_eq!(ease.kind, "function");
        assert!(index.shows_toolbar(
            "ease_to_line",
            "z_call.rs",
            Some(ease.start_line),
            None,
            NameRole::Value
        ));
        assert!(index.shows_toolbar(
            "ease_to_line",
            "z_call.rs",
            Some(call_line),
            None,
            NameRole::Value
        ));
        let resolved = index
            .resolve_at("ease_to_line", "z_call.rs", Some(call_line))
            .unwrap();
        assert_eq!(resolved.best.path, "z_call.rs");
        assert_eq!(resolved.best.start_line, ease.start_line);
        assert_eq!(resolved.best.kind, "function");
        assert!(
            resolved
                .alternatives
                .iter()
                .any(|symbol| symbol.path == "m_other.rs" && symbol.name == "ease_to_line")
        );
        for name in [
            "crate_fn",
            "in_path",
            "private_fn",
            "nested",
            "method",
            "work",
        ] {
            let symbol = find(name, "z_call.rs");
            assert_eq!(symbol.kind, "function", "{name}");
            assert!(
                index.shows_toolbar(
                    name,
                    "z_call.rs",
                    Some(symbol.start_line),
                    None,
                    NameRole::Value
                ),
                "{name}"
            );
        }
        let message = find("message", "z_call.rs");
        assert_eq!(message.kind, "binding");
        assert!(!index.shows_toolbar(
            "message",
            "z_call.rs",
            Some(message.start_line),
            None,
            NameRole::Value
        ));
        let path = index.call_path_for(&ease.address);
        assert!(path.definitions >= 2);
        assert_eq!(path.address, ease.address);
        assert!(path.chains.iter().any(|chain| {
            chain.iter().any(|site| {
                site.name == "scroll_code"
                    && site.path == "z_call.rs"
                    && site.line == scroll.start_line
                    && site.address == scroll.address
            }) && chain
                .last()
                .is_some_and(|site| site.address == ease.address)
        }));
        let other = find("ease_to_line", "m_other.rs");
        let other_path = index.call_path_for(&other.address);
        assert!(
            other_path
                .chains
                .iter()
                .all(|chain| chain.iter().all(|site| site.address != scroll.address)),
            "the other file's ease_to_line does not take scroll_code, got {other_path:?}"
        );
        let from = format!("{}:{}:scroll_code", scroll.path, scroll.start_line);
        let to = format!("{}:{}:ease_to_line", ease.path, ease.start_line);
        let sites = super::sites_for_edge(&index, &from, &to);
        assert!(
            sites.iter().any(|site| {
                site.line == call_line && site.path == "z_call.rs" && site.text == "ease_to_line("
            }),
            "{sites:?}"
        );
        let nested = find("nested", "z_call.rs");
        let nested_sites = super::call_sites_in(nested, "ease_to_line");
        assert!(
            nested_sites
                .iter()
                .any(|site| site.text == "ease_to_line(" && site.path == "z_call.rs")
        );
        assert!(index.truncated);
        assert!(
            index
                .symbols
                .iter()
                .any(|symbol| symbol.path == "z_call.rs")
        );
    }

    #[test]
    fn field_click_resolves_to_the_struct_field_and_the_local_use_to_the_let() {
        let temp = temp_dir();
        fs::create_dir_all(temp.0.join("src")).unwrap();
        let source = "\
struct RawSpan {
    start: usize,
    end: usize,
}

struct Other {
    start: u8,
}

fn start() {}

fn paint(left: &RawSpan) {
    let start = left.start;
    let _ = start;
    left.start();
    RawSpan { start, end: 0 }
}

fn width_only() {
    let width = 1;
    let _ = left.width;
    left.width();
}

fn width() {}

fn only_local() {
    let gap = 1;
    left.gap();
    let _ = left.gap;
    let _ = gap;
}
";
        fs::write(temp.0.join("src/highlight.rs"), source).unwrap();
        fs::write(
            temp.0.join("src/other.rs"),
            "\
struct Far {
    start: usize,
}

enum Mark {
    At { start: u8 },
}
",
        )
        .unwrap();
        let index = index_repo(&temp.0);
        let path = "src/highlight.rs";
        let access_line = line_of(source, "let start = left.start");
        let access = line_text(source, access_line);
        let field = index
            .resolve_at_byte("start", path, access_line, field_col(access, "start"))
            .unwrap();
        assert_eq!(field.best.kind, "field");
        assert_eq!(field.best.path, path);
        assert_eq!(field.best.enclosing.as_deref(), Some("RawSpan"));
        assert_eq!(field.best.start_line, line_of(source, "start: usize"));
        assert!(
            field.alternatives.iter().any(
                |symbol| symbol.kind == "field" && symbol.enclosing.as_deref() == Some("Other")
            )
        );
        assert!(field.alternatives.iter().any(|symbol| {
            symbol.kind == "field"
                && symbol.path == "src/other.rs"
                && symbol.enclosing.as_deref() == Some("Far")
        }));
        assert!(
            field.alternatives.iter().any(|symbol| {
                symbol.kind == "field"
                    && symbol.path == "src/other.rs"
                    && symbol.enclosing.as_deref() == Some("At")
                    && symbol.address.contains("enum:Mark@")
            }),
            "an enum variant field parents to the variant, {:?}",
            field
                .alternatives
                .iter()
                .map(|symbol| {
                    (
                        symbol.path.as_str(),
                        symbol.enclosing.as_deref(),
                        symbol.address.as_str(),
                    )
                })
                .collect::<Vec<_>>()
        );
        assert!(
            field
                .alternatives
                .iter()
                .all(|symbol| symbol.kind == "field")
        );

        let use_line = line_of(source, "let _ = start");
        let local = index
            .resolve_at_byte(
                "start",
                path,
                use_line,
                value_col(line_text(source, use_line), "start"),
            )
            .unwrap();
        assert_eq!(local.best.kind, "binding");
        assert_eq!(local.best.path, path);
        assert_eq!(local.best.start_line, access_line);

        let shorthand_line = line_of(source, "RawSpan { start, end: 0 }");
        let shorthand = line_text(source, shorthand_line);
        let shorthand_hit = index
            .resolve_at_byte("start", path, shorthand_line, value_col(shorthand, "start"))
            .unwrap();
        assert_eq!(shorthand_hit.best.kind, "binding");
        let end_at = shorthand.find("end:").unwrap() as u32;
        let end_field = index
            .resolve_at_byte("end", path, shorthand_line, end_at)
            .unwrap();
        assert_eq!(end_field.best.kind, "field");
        assert_eq!(end_field.best.enclosing.as_deref(), Some("RawSpan"));

        let call_line = line_of(source, "left.start()");
        assert!(
            index
                .resolve_at_byte(
                    "start",
                    path,
                    call_line,
                    field_col(line_text(source, call_line), "start"),
                )
                .is_none(),
            "left.start() is an unknown receiver and does not bind to fn start"
        );

        let width_line = line_of(source, "let _ = left.width");
        assert!(
            index
                .resolve_at_byte(
                    "width",
                    path,
                    width_line,
                    field_col(line_text(source, width_line), "width"),
                )
                .is_none()
        );
        let width_call = line_of(source, "left.width()");
        assert!(
            index
                .resolve_at_byte(
                    "width",
                    path,
                    width_call,
                    field_col(line_text(source, width_call), "width"),
                )
                .is_none(),
            "left.width() does not bind to fn width"
        );
        let width_use = line_of(source, "let width = 1");
        let width_local = index
            .resolve_at_byte(
                "width",
                path,
                width_use,
                value_col(line_text(source, width_use), "width"),
            )
            .unwrap();
        assert_eq!(width_local.best.kind, "binding");

        let gap_field = line_of(source, "let _ = left.gap");
        let gap_call = line_of(source, "left.gap()");
        let gap_use = line_of(source, "let _ = gap");
        assert!(
            index
                .resolve_at_byte(
                    "gap",
                    path,
                    gap_field,
                    field_col(line_text(source, gap_field), "gap"),
                )
                .is_none()
        );
        assert!(
            index
                .resolve_at_byte(
                    "gap",
                    path,
                    gap_call,
                    field_col(line_text(source, gap_call), "gap"),
                )
                .is_none()
        );
        let gap_local = index
            .resolve_at_byte(
                "gap",
                path,
                gap_use,
                value_col(line_text(source, gap_use), "gap"),
            )
            .unwrap();
        assert_eq!(gap_local.best.kind, "binding");
        assert_eq!(gap_local.best.start_line, line_of(source, "let gap = 1"));
    }

    #[test]
    fn attribute_names_do_not_resolve_to_value_bindings() {
        let temp = temp_dir();
        let python = "\
class RawSpan:
    start: int

    def read(self):
        self.end = 1
        return self.end

def start(left):
    return 1

def paint(left):
    start = 1
    return left.start + start

def call(left):
    start = 1
    return left.start()
";
        let javascript = "\
class RawSpan {
  start = 0;
}
function start() {
  return 1;
}
function paint(left) {
  const start = 1;
  return left.start + start;
}
function call(left) {
  const start = 1;
  return left.start();
}
function keep(start) {
  const item = { start };
  return item;
}
";
        let typescript = "\
interface RawSpan {
  start: number;
}
function start(): number {
  return 1;
}
function paint(left: RawSpan): number {
  const start = 1;
  return left.start + start;
}
function call(left: RawSpan): number {
  const start = 1;
  return left.start();
}
";
        fs::write(temp.0.join("app.py"), python).unwrap();
        fs::write(temp.0.join("web.js"), javascript).unwrap();
        fs::write(temp.0.join("web.ts"), typescript).unwrap();
        let index = index_repo(&temp.0);

        let py_access = line_of(python, "return left.start + start");
        let py_field = index
            .resolve_at_byte(
                "start",
                "app.py",
                py_access,
                field_col(line_text(python, py_access), "start"),
            )
            .unwrap();
        assert_eq!(py_field.best.kind, "field");
        assert_eq!(py_field.best.enclosing.as_deref(), Some("RawSpan"));
        assert_eq!(py_field.best.start_line, line_of(python, "start: int"));
        let py_use = index
            .resolve_at_byte(
                "start",
                "app.py",
                py_access,
                value_col(line_text(python, py_access), "start"),
            )
            .unwrap();
        assert_eq!(py_use.best.kind, "binding");
        assert_eq!(py_use.best.start_line, line_of(python, "start = 1"));
        let py_call = line_of(python, "return left.start()");
        assert!(
            index
                .resolve_at_byte(
                    "start",
                    "app.py",
                    py_call,
                    field_col(line_text(python, py_call), "start"),
                )
                .is_none(),
            "left.start() does not bind to def start"
        );
        let py_end = line_of(python, "return self.end");
        let py_attr = index
            .resolve_at_byte(
                "end",
                "app.py",
                py_end,
                field_col(line_text(python, py_end), "end"),
            )
            .unwrap();
        assert_eq!(py_attr.best.kind, "field");
        assert_eq!(py_attr.best.start_line, line_of(python, "self.end = 1"));

        let js_access = line_of(javascript, "return left.start + start");
        let js_field = index
            .resolve_at_byte(
                "start",
                "web.js",
                js_access,
                field_col(line_text(javascript, js_access), "start"),
            )
            .unwrap();
        assert_eq!(js_field.best.kind, "field");
        assert_eq!(js_field.best.start_line, line_of(javascript, "start = 0"));
        let js_use = index
            .resolve_at_byte(
                "start",
                "web.js",
                js_access,
                value_col(line_text(javascript, js_access), "start"),
            )
            .unwrap();
        assert_eq!(js_use.best.kind, "binding");
        let js_call = line_of(javascript, "return left.start()");
        assert!(
            index
                .resolve_at_byte(
                    "start",
                    "web.js",
                    js_call,
                    field_col(line_text(javascript, js_call), "start"),
                )
                .is_none(),
            "left.start() does not bind to function start"
        );
        let js_short = line_of(javascript, "const item = { start }");
        let js_value = index
            .resolve_at_byte(
                "start",
                "web.js",
                js_short,
                value_col(line_text(javascript, js_short), "start"),
            )
            .unwrap();
        assert_eq!(js_value.best.kind, "binding");

        let ts_access = line_of(typescript, "return left.start + start");
        let ts_field = index
            .resolve_at_byte(
                "start",
                "web.ts",
                ts_access,
                field_col(line_text(typescript, ts_access), "start"),
            )
            .unwrap();
        assert_eq!(ts_field.best.kind, "field");
        assert_eq!(
            ts_field.best.start_line,
            line_of(typescript, "start: number")
        );
        let ts_use = index
            .resolve_at_byte(
                "start",
                "web.ts",
                ts_access,
                value_col(line_text(typescript, ts_access), "start"),
            )
            .unwrap();
        assert_eq!(ts_use.best.kind, "binding");
        let ts_call = line_of(typescript, "return left.start()");
        assert!(
            index
                .resolve_at_byte(
                    "start",
                    "web.ts",
                    ts_call,
                    field_col(line_text(typescript, ts_call), "start"),
                )
                .is_none(),
            "left.start() does not bind to function start"
        );
    }

    #[test]
    fn nested_bindings_and_overloads_are_different_addresses() {
        let temp = temp_dir();
        fs::write(
            temp.0.join("main.rs"),
            "\
fn parse(src: &str) {
    let name = \"x\";
    fn inner() {
        let name = \"y\";
    }
}
mod a {
    fn foo() {}
    fn bar() { foo(); }
}
mod b {
    fn foo() {}
}
",
        )
        .unwrap();
        fs::write(
            temp.0.join("Box.java"),
            "\
class Box {
    void put(int x) {}
    void put(String x) {}
    void run() { put(1); }
}
",
        )
        .unwrap();
        fs::write(
            temp.0.join("main.go"),
            "\
package main
func ping() {}
type Server struct{}
func (s Server) ping() {}
",
        )
        .unwrap();
        fs::write(
            temp.0.join("main.c"),
            "\
int length;
void left(void) { int length; }
void right(void) { int length; }
",
        )
        .unwrap();
        let index = super::index_repo(&temp.0);
        let names: Vec<&super::Symbol> = index
            .symbols
            .iter()
            .filter(|symbol| symbol.path == "main.rs" && symbol.name == "name")
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert_ne!(names[0].address, names[1].address);
        assert!(names.iter().any(|symbol| {
            symbol.address.contains("/fn:parse@") && symbol.address.ends_with("/var:name@b30")
        }));
        assert!(names.iter().any(|symbol| {
            symbol.address.contains("/fn:inner@") && symbol.address.contains("/var:name@b")
        }));
        let inner_use = index
            .resolve_at_byte(
                "name",
                "main.rs",
                4,
                value_col("        let name = \"y\";", "name"),
            )
            .unwrap();
        assert!(inner_use.unique);
        assert!(inner_use.best.address.contains("/fn:inner@"));
        let outer_use = index
            .resolve_at_byte(
                "name",
                "main.rs",
                2,
                value_col("    let name = \"x\";", "name"),
            )
            .unwrap();
        assert!(outer_use.unique);
        assert!(!outer_use.best.address.contains("/fn:inner@"));
        assert_ne!(inner_use.best.address, outer_use.best.address);

        let foos: Vec<&super::Symbol> = index
            .symbols
            .iter()
            .filter(|symbol| symbol.path == "main.rs" && symbol.name == "foo")
            .collect();
        assert_eq!(foos.len(), 2);
        assert_ne!(foos[0].address, foos[1].address);
        let bar_line = line_of(
            "\
fn parse(src: &str) {
    let name = \"x\";
    fn inner() {
        let name = \"y\";
    }
}
mod a {
    fn foo() {}
    fn bar() { foo(); }
}
mod b {
    fn foo() {}
}
",
            "fn bar()",
        );
        let call_col = value_col("    fn bar() { foo(); }", "foo");
        let inside = index
            .resolve_at_byte("foo", "main.rs", bar_line, call_col)
            .unwrap();
        assert!(inside.unique, "{:?}", inside.best.address);
        assert!(
            inside.best.address.contains("/mod:a@"),
            "{}",
            inside.best.address
        );

        let puts: Vec<&super::Symbol> = index
            .symbols
            .iter()
            .filter(|symbol| symbol.path == "Box.java" && symbol.name == "put")
            .collect();
        assert_eq!(puts.len(), 2);
        assert_ne!(puts[0].address, puts[1].address);
        assert!(puts.iter().all(|symbol| symbol.kind == "function"));
        let call = index
            .resolve_at_byte("put", "Box.java", line_of("class Box {\n    void put(int x) {}\n    void put(String x) {}\n    void run() { put(1); }\n}", "void run()"), value_col("    void run() { put(1); }", "put"))
            .unwrap();
        assert!(!call.unique, "overloads stay a candidate list");
        assert_eq!(call.best.kind, "function");

        let go_ping: Vec<&super::Symbol> = index
            .symbols
            .iter()
            .filter(|symbol| symbol.path == "main.go" && symbol.name == "ping")
            .collect();
        assert_eq!(go_ping.len(), 2);
        assert_ne!(go_ping[0].address, go_ping[1].address);
        assert!(
            go_ping
                .iter()
                .any(|symbol| symbol.enclosing.as_deref() == Some("Server"))
        );

        let lengths: Vec<&super::Symbol> = index
            .symbols
            .iter()
            .filter(|symbol| {
                symbol.path == "main.c"
                    && symbol.name == "length"
                    && symbol.kind == "binding"
                    && symbol.address.contains("/fn:")
            })
            .collect();
        assert_eq!(lengths.len(), 2);
        assert_ne!(lengths[0].address, lengths[1].address);
        assert!(
            lengths[0].address.contains("/fn:left@") ^ lengths[1].address.contains("/fn:left@")
        );
    }

    #[test]
    fn identical_blobs_share_one_archive_and_an_edit_does_not() {
        let temp = temp_dir();
        let repo = temp.0.join("repo");
        let cache_root = temp.0.join("cache");
        fs::create_dir_all(repo.join("src")).unwrap();
        let shared = "fn parse() { let name = 1; }\n";
        fs::write(repo.join("src/a.rs"), shared).unwrap();
        fs::write(repo.join("src/b.rs"), shared).unwrap();
        fs::write(repo.join("src/c.rs"), "fn parse() { let name = 2; }\n").unwrap();
        let cache = reviewable_model::Cache::open(&cache_root);
        let index = super::index_repo_cached(&repo, Some(&cache));
        let blobs = rkyv_count(&version_dir(&cache_root, "blobs"));
        let trees = rkyv_count(&version_dir(&cache_root, "trees"));
        assert_eq!(
            blobs, 2,
            "two distinct blobs share a grammar and one archive each"
        );
        assert_eq!(trees, 1, "the worktree join is one tree archive");
        let again = super::index_repo_cached(&repo, Some(&cache));
        assert_eq!(rkyv_count(&version_dir(&cache_root, "blobs")), blobs);
        assert_eq!(rkyv_count(&version_dir(&cache_root, "trees")), trees);
        assert_eq!(again.symbols.len(), index.symbols.len());
        let address = |path: &str| {
            index
                .symbols
                .iter()
                .find(|symbol| symbol.path == path && symbol.name == "parse")
                .unwrap()
                .address
                .clone()
        };
        assert_ne!(address("src/a.rs"), address("src/b.rs"));
        assert_ne!(address("src/a.rs"), address("src/c.rs"));
        let edited = repo.join("src/c.rs");
        fs::write(&edited, "fn parse() { let name = 3; }\n").unwrap();
        let _ = super::index_repo_cached(&repo, Some(&cache));
        assert_eq!(
            rkyv_count(&version_dir(&cache_root, "blobs")),
            3,
            "an edit is a new blob id and the old archive stays"
        );
        assert_eq!(
            rkyv_count(&version_dir(&cache_root, "trees")),
            2,
            "the previous tree archive stays until eviction"
        );
        assert!(
            cache
                .blob_path(
                    "rust",
                    &reviewable_model::blob_id(
                        shared.as_bytes(),
                        reviewable_model::ObjectHash::Sha1
                    )
                )
                .exists()
        );
    }

    fn version_dir(root: &std::path::Path, kind: &str) -> PathBuf {
        root.join("code")
            .join(reviewable_model::cache::FORMAT_VERSION)
            .join(kind)
    }

    fn rkyv_count(root: &std::path::Path) -> usize {
        let mut count = 0;
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().and_then(|ext| ext.to_str()) == Some("rkyv") {
                    count += 1;
                }
            }
        }
        count
    }

    fn line_of(source: &str, needle: &str) -> u32 {
        let at = source
            .find(needle)
            .unwrap_or_else(|| panic!("missing {needle}"));
        u32::try_from(source[..at].bytes().filter(|byte| *byte == b'\n').count()).unwrap() + 1
    }

    fn line_text(source: &str, line: u32) -> &str {
        source.lines().nth(line as usize - 1).unwrap()
    }

    fn field_col(line: &str, name: &str) -> u32 {
        let dotted = format!(".{name}");
        let at = line
            .find(&dotted)
            .unwrap_or_else(|| panic!("missing {dotted}"));
        u32::try_from(at + 1).unwrap()
    }

    fn value_col(line: &str, name: &str) -> u32 {
        let bytes = line.as_bytes();
        let needle = name.as_bytes();
        let mut index = 0usize;
        while index + needle.len() <= bytes.len() {
            let end = index + needle.len();
            let matched = &bytes[index..end] == needle;
            let prev_ok = index == 0 || !super::is_ident_byte(bytes[index - 1]);
            let next_ok = end == bytes.len() || !super::is_ident_byte(bytes[end]);
            let not_field = index == 0 || bytes[index - 1] != b'.';
            if matched && prev_ok && next_ok && not_field {
                return u32::try_from(index).unwrap();
            }
            index += 1;
        }
        panic!("missing value {name} in {line}");
    }

    #[test]
    fn definition_name_byte_stays_that_definition_when_other_files_reuse_it() {
        let temp = temp_dir();
        fs::create_dir_all(temp.0.join("src")).unwrap();
        let app = "\
struct App;
impl App {
    fn ui(&mut self, ui: i32) {
        let _ = ui;
    }
}
";
        fs::write(temp.0.join("src/app.rs"), app).unwrap();
        fs::write(
            temp.0.join("src/gallery.rs"),
            "fn ui(ui: i32) { let _ = ui; }\n",
        )
        .unwrap();
        let index = index_repo(&temp.0);
        let signature = "    fn ui(&mut self, ui: i32) {";
        let line = line_of(app, signature);
        let name_col = value_col(signature, "ui");
        let param_at = signature.find("self, ui").unwrap() + "self, ".len();
        let param_col = u32::try_from(param_at).unwrap();
        let resolved = index
            .resolve_at_byte("ui", "src/app.rs", line, name_col)
            .unwrap();
        assert!(resolved.unique);
        assert_eq!(resolved.best.kind, "function");
        assert_eq!(resolved.best.path, "src/app.rs");
        assert!(resolved.best.address.contains("src/app.rs"));
        assert!(resolved.best.address.contains("/fn:ui@"));
        assert!(!resolved.best.address.contains("/var:"));
        let other = index
            .symbols
            .iter()
            .find(|symbol| {
                symbol.path == "src/gallery.rs" && symbol.name == "ui" && symbol.kind == "function"
            })
            .unwrap();
        assert_ne!(resolved.best.address, other.address);
        assert!(
            resolved
                .alternatives
                .iter()
                .any(|symbol| symbol.address == other.address)
        );
        let role = index.role_at("src/app.rs", line, name_col);
        assert!(index.shows_toolbar("ui", "src/app.rs", Some(line), Some(name_col), role));
        assert!(!index.shows_toolbar(
            "ui",
            "src/app.rs",
            Some(line),
            Some(param_col),
            index.role_at("src/app.rs", line, param_col)
        ));
    }

    #[test]
    fn ambiguous_reference_does_not_offer_a_hover_jump() {
        let temp = temp_dir();
        let source = "\
class Box {
    void put(int x) {}
    void put(String x) {}
    void run() { put(1); }
}
";
        fs::write(temp.0.join("Box.java"), source).unwrap();
        let index = index_repo(&temp.0);
        let call = "    void run() { put(1); }";
        let line = line_of(source, call);
        let column = value_col(call, "put");
        let resolved = index
            .resolve_at_byte("put", "Box.java", line, column)
            .unwrap();
        assert!(!resolved.unique);
        assert!(!index.shows_toolbar(
            "put",
            "Box.java",
            Some(line),
            Some(column),
            index.role_at("Box.java", line, column)
        ));
    }
}
