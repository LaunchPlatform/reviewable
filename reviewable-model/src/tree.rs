//! Cross-file model keyed by a tree id.
//!
//! Facts that depend on one blob stay in the file model. A name that the file
//! could not resolve is a candidate list here, or one target when the tree
//! has a single definition.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::address::Focus;
use crate::address::symbol_focus;
use crate::model::CALL_METHOD;
use crate::model::CALL_SCOPED;
use crate::model::KIND_FN;
use crate::model::KIND_VAR;
use crate::model::NONE;
use crate::model::PackedFile;
use crate::model::REF_CALL;
use crate::model::REF_VALUE;
use crate::model::ResolvedId;
use crate::model::call_owner;
use crate::model::decode_name;
use crate::model::encode_name;
use crate::model::idx;
use crate::model::resolve_call_site;
use crate::model::type_key;

/// A non-variable definition indexed across all files in a [`TreeModel`].
#[derive(Clone, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct TreeDef {
    /// Index into [`TreeModel::paths`].
    pub path_index: u32,
    /// Symbol kind tag from [`crate::model`] (`KIND_*`).
    pub kind: u8,
    /// Unqualified symbol display name.
    pub name: String,
    /// `#sym/...` fragment. The scheme and commit are added by the window.
    pub symbol: String,
}

/// A cross-file call or function-value reference stored in a [`TreeModel`].
#[derive(Clone, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct TreeCall {
    /// Index into [`TreeModel::paths`].
    pub path_index: u32,
    /// Referenced callee display name.
    pub name: String,
    /// Inclusive start byte offset in the calling file.
    pub start: u32,
    /// Exclusive end byte offset in the calling file.
    pub end: u32,
    /// Enclosing caller symbol fragment (`#sym/...`), or empty at file scope.
    pub origin: String,
    /// `path#sym/...` when the target is unique. Empty when it is not.
    pub target: String,
    /// Candidate target locators when resolution is ambiguous.
    pub candidates: Vec<String>,
    /// [`crate::model::CALL_BARE`] family. A dynamic call stays unresolved.
    pub form: u8,
    /// Receiver or path text. Empty when the call has none.
    pub qualifier: String,
    /// Enclosing type for `self` / `this` / the receiver parameter. Empty otherwise.
    pub owner: String,
    /// The name was passed as a value. A direct call is false.
    pub value: bool,
}

/// Cross-file definition index and resolved call table for a full repository tree.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize,
)]
pub struct TreeModel {
    /// Repository-relative paths indexed by `path_index`.
    pub paths: Vec<String>,
    /// Git blob ids parallel to [`Self::paths`].
    pub blob_ids: Vec<String>,
    /// Grammar ids parallel to [`Self::paths`].
    pub grammars: Vec<String>,
    /// All indexed non-variable definitions across the tree.
    pub defs: Vec<TreeDef>,
    /// Sorted unique definition names.
    pub names: Vec<String>,
    /// Two `u32`s per name: start and end into [`Self::name_defs`].
    pub name_range: Vec<u32>,
    /// Indices into [`Self::defs`] grouped by [`Self::names`].
    pub name_defs: Vec<u32>,
    /// Direct calls and function-value references across all files.
    pub calls: Vec<TreeCall>,
}

/// Borrowed input entry for one file when constructing a [`TreeModel`].
#[derive(Debug)]
pub struct TreeInput<'a> {
    /// Repository-relative slash-separated path.
    pub path: &'a str,
    /// Git blob object id for this file version.
    pub blob_id: &'a str,
    /// Language grammar id from [`crate::language::Language::id`].
    pub grammar: &'a str,
    /// Published per-file symbol and site model.
    pub file: &'a PackedFile,
}

/// Builds a cross-file [`TreeModel`] from a slice of published file models.
pub fn build(inputs: &[TreeInput<'_>]) -> TreeModel {
    let (paths, blob_ids, grammars, defs, owned) = collect_file_defs(inputs);
    let (names, name_range, name_defs) = merge_name_index(owned);
    let calls = resolve_tree_calls(inputs, &names, &name_range, &name_defs, &defs, &paths);
    TreeModel {
        paths,
        blob_ids,
        grammars,
        defs,
        names,
        name_range,
        name_defs,
        calls,
    }
}

type CollectedDefs = (
    Vec<String>,
    Vec<String>,
    Vec<String>,
    Vec<TreeDef>,
    Vec<BTreeMap<String, Vec<u32>>>,
);

fn collect_file_defs(inputs: &[TreeInput<'_>]) -> CollectedDefs {
    let mut paths = Vec::new();
    let mut blob_ids = Vec::new();
    let mut grammars = Vec::new();
    let mut defs = Vec::new();
    let mut owned = Vec::new();
    for input in inputs {
        let path_index = u32::try_from(paths.len()).unwrap_or(u32::MAX);
        paths.push(input.path.to_owned());
        blob_ids.push(input.blob_id.to_owned());
        grammars.push(input.grammar.to_owned());
        let mut by_name: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        for (index, symbol) in input.file.symbols.iter().enumerate() {
            if symbol.kind == KIND_VAR {
                continue;
            }
            let id = u32::try_from(index).unwrap_or(NONE);
            let Some(Focus::Symbol { segments }) = symbol_focus(input.file, id) else {
                continue;
            };
            let name = input
                .file
                .strings
                .get(idx(symbol.name))
                .cloned()
                .unwrap_or_else(|| "_".to_owned());
            let symbol_text = format_symbol(&segments);
            let def_index = u32::try_from(defs.len()).unwrap_or(u32::MAX);
            defs.push(TreeDef {
                path_index,
                kind: symbol.kind,
                name: name.clone(),
                symbol: symbol_text,
            });
            by_name.entry(name).or_default().push(def_index);
        }
        owned.push(by_name);
    }
    (paths, blob_ids, grammars, defs, owned)
}

fn merge_name_index(owned: Vec<BTreeMap<String, Vec<u32>>>) -> (Vec<String>, Vec<u32>, Vec<u32>) {
    let mut names = Vec::new();
    let mut name_defs = Vec::new();
    let mut name_range = Vec::new();
    let mut merged: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for map in owned {
        for (name, ids) in map {
            merged.entry(name).or_default().extend(ids);
        }
    }
    for (name, ids) in merged {
        let start = u32::try_from(name_defs.len()).unwrap_or(u32::MAX);
        name_defs.extend(ids);
        let end = u32::try_from(name_defs.len()).unwrap_or(u32::MAX);
        names.push(name);
        name_range.push(start);
        name_range.push(end);
    }
    (names, name_range, name_defs)
}

fn resolve_tree_calls(
    inputs: &[TreeInput<'_>],
    names: &[String],
    name_range: &[u32],
    name_defs: &[u32],
    defs: &[TreeDef],
    paths: &[String],
) -> Vec<TreeCall> {
    let mut calls = Vec::new();
    for (path_index, input) in inputs.iter().enumerate() {
        let path_index = u32::try_from(path_index).unwrap_or(u32::MAX);
        for (site_index, site) in input.file.sites.iter().enumerate() {
            if !matches!(site.ref_kind, REF_CALL | REF_VALUE) {
                continue;
            }
            let name = input
                .file
                .strings
                .get(idx(site.name))
                .cloned()
                .unwrap_or_default();
            let qualifier = input
                .file
                .strings
                .get(idx(site.qualifier))
                .cloned()
                .unwrap_or_default();
            let origin = if site.origin == NONE {
                String::new()
            } else {
                match symbol_focus(input.file, site.origin) {
                    Some(Focus::Symbol { segments }) => format_symbol(&segments),
                    _ => String::new(),
                }
            };
            let receiver_type = call_owner(input.file, site);
            let value = site.ref_kind == REF_VALUE;
            let resolved = if value && site.target != NONE {
                ResolvedId::Unique(site.target)
            } else if value && site.form == CALL_SCOPED {
                // A qualified path already failed. Do not attach another name.
                ResolvedId::Candidates(vec![0, 1])
            } else if value {
                ResolvedId::Candidates(Vec::new())
            } else {
                resolve_call_site(input.file, site_index)
            };
            let (target, candidates) = if let Some(id) = resolved.clone().unique() {
                (locator(input.path, input.file, id), Vec::new())
            } else if matches!(&resolved, ResolvedId::Candidates(ids) if !ids.is_empty()) {
                // Overloads and other same-file ties stay unresolved. A later
                // file must not win by display name.
                (String::new(), Vec::new())
            } else {
                cross_file(
                    names,
                    name_range,
                    name_defs,
                    defs,
                    paths,
                    &CallShape {
                        name: &name,
                        form: site.form,
                        qualifier: &qualifier,
                        owner: &receiver_type,
                    },
                )
            };
            calls.push(TreeCall {
                path_index,
                name,
                start: site.start,
                end: site.end,
                origin,
                target,
                candidates,
                form: site.form,
                qualifier,
                owner: receiver_type,
                value,
            });
        }
    }
    calls
}

/// Validates and deserializes a [`TreeModel`] from archived `rkyv` bytes.
pub fn from_archived_bytes(bytes: &[u8]) -> Option<TreeModel> {
    let archived = rkyv::access::<ArchivedTreeModel, rkyv::rancor::Error>(bytes).ok()?;
    rkyv::deserialize::<TreeModel, rkyv::rancor::Error>(archived).ok()
}

/// Looks up all definitions matching `name` and `kind` in `model`.
pub fn lookup<'a>(model: &'a TreeModel, name: &str, kind: u8) -> Vec<&'a TreeDef> {
    let Some(index) = model.names.iter().position(|item| item == name) else {
        return Vec::new();
    };
    let start = idx(model.name_range[index * 2]);
    let end = idx(model.name_range[index * 2 + 1]);
    model.name_defs[start..end]
        .iter()
        .filter_map(|&id| model.defs.get(idx(id)))
        .filter(|def| def.kind == kind)
        .collect()
}

struct CallShape<'a> {
    name: &'a str,
    form: u8,
    qualifier: &'a str,
    owner: &'a str,
}

fn cross_file(
    names: &[String],
    name_range: &[u32],
    name_defs: &[u32],
    defs: &[TreeDef],
    paths: &[String],
    call: &CallShape<'_>,
) -> (String, Vec<String>) {
    if call.form == crate::model::CALL_DYNAMIC {
        return (String::new(), Vec::new());
    }
    let hits = name_defs_of(names, name_range, name_defs, defs, call.name);
    if call.form == CALL_METHOD {
        if call.owner.is_empty() {
            return (String::new(), Vec::new());
        }
        return unique_locators(paths, &methods_on(hits, call.owner));
    }
    if call.form == CALL_SCOPED {
        if is_receiver_word(call.qualifier) {
            if call.owner.is_empty() {
                return (String::new(), Vec::new());
            }
            return unique_locators(paths, &methods_on(hits, call.owner));
        }
        if type_exists_anywhere(defs, call.qualifier) {
            return unique_locators(paths, &methods_on(hits, call.qualifier));
        }
    }
    let bare: Vec<&TreeDef> = hits.into_iter().filter(|def| bare_visible(def)).collect();
    unique_locators(paths, &bare)
}

fn name_defs_of<'a>(
    names: &[String],
    name_range: &[u32],
    name_defs: &[u32],
    defs: &'a [TreeDef],
    name: &str,
) -> Vec<&'a TreeDef> {
    let Some(index) = names.iter().position(|item| item == name) else {
        return Vec::new();
    };
    let start = idx(name_range[index * 2]);
    let end = idx(name_range[index * 2 + 1]);
    name_defs[start..end]
        .iter()
        .filter_map(|&id| defs.get(idx(id)))
        .filter(|def| def.kind == KIND_FN)
        .collect()
}

fn methods_on<'a>(hits: Vec<&'a TreeDef>, owner: &str) -> Vec<&'a TreeDef> {
    let owner = type_key(owner);
    if owner.is_empty() {
        return Vec::new();
    }
    hits.into_iter()
        .filter(|def| on_type(&def.symbol, owner))
        .collect()
}

fn type_exists_anywhere(defs: &[TreeDef], name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    defs.iter().any(|def| {
        def.name == name
            && matches!(
                def.kind,
                crate::model::KIND_CLASS
                    | crate::model::KIND_STRUCT
                    | crate::model::KIND_ENUM
                    | crate::model::KIND_UNION
                    | crate::model::KIND_TRAIT
                    | crate::model::KIND_IMPL
                    | crate::model::KIND_TYPE
                    | crate::model::KIND_IFACE
            )
    })
}

fn unique_locators(paths: &[String], hits: &[&TreeDef]) -> (String, Vec<String>) {
    let locators: Vec<String> = hits
        .iter()
        .map(|def| format!("{}{}", paths[idx(def.path_index)], def.symbol))
        .collect();
    if locators.len() == 1 {
        (locators[0].clone(), Vec::new())
    } else {
        (String::new(), Vec::new())
    }
}

fn bare_visible(def: &TreeDef) -> bool {
    // A function inside a nested module is not a bare `show()` in another file.
    // The call inside that module resolves there. A root function has no parent.
    parent_kind_and_name(&def.symbol).is_none()
}

/// A method of the type keyed `owner`. Impl labels match by [`type_key`], so
/// the impls of one type in different files agree however each names it.
fn on_type(symbol: &str, owner: &str) -> bool {
    let Some((kind, name)) = parent_kind_and_name(symbol) else {
        return false;
    };
    is_type_address_kind(kind) && type_key(&decode_name(name)) == owner
}

fn parent_kind_and_name(symbol: &str) -> Option<(&str, &str)> {
    let rest = symbol.strip_prefix("#sym/")?;
    let mut previous = None;
    let mut last = None;
    for part in rest.split('/') {
        previous = last;
        last = Some(part);
    }
    let parent = previous?;
    let (kind, rest) = parent.split_once(':')?;
    let (name, _) = rest.split_once("@b")?;
    if kind.is_empty() || name.is_empty() {
        None
    } else {
        Some((kind, name))
    }
}

fn is_type_address_kind(kind: &str) -> bool {
    matches!(
        kind,
        "class" | "struct" | "enum" | "union" | "trait" | "impl" | "type" | "iface"
    )
}

fn is_receiver_word(name: &str) -> bool {
    matches!(name, "self" | "Self" | "super" | "this" | "cls" | "me")
}

fn locator(path: &str, file: &PackedFile, id: u32) -> String {
    match symbol_focus(file, id) {
        Some(Focus::Symbol { segments }) => format!("{path}{}", format_symbol(&segments)),
        _ => String::new(),
    }
}

fn format_symbol(segments: &[crate::address::Segment]) -> String {
    let mut out = String::from("#sym");
    for segment in segments {
        out.push('/');
        out.push_str(&segment.kind);
        out.push(':');
        out.push_str(&encode_name(&segment.name));
        let _ = write!(out, "@b{}", segment.byte);
    }
    out
}
