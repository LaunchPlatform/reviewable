//! Cross-file model keyed by a tree id.
//!
//! Facts that depend on one blob stay in the file model. A name that the file
//! could not resolve is a candidate list here, or one target when the tree
//! has a single definition.

use crate::address::Focus;
use crate::address::symbol_focus;
use crate::model::KIND_FN;
use crate::model::KIND_VAR;
use crate::model::NONE;
use crate::model::PackedFile;
use crate::model::REF_CALL;

#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct TreeDef {
    pub path_index: u32,
    pub kind: u8,
    pub name: String,
    /// `#sym/...` fragment. The scheme and commit are added by the window.
    pub symbol: String,
}

#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct TreeCall {
    pub path_index: u32,
    pub name: String,
    pub start: u32,
    pub end: u32,
    pub origin: String,
    /// `path#sym/...` when the target is unique. Empty when it is not.
    pub target: String,
    pub candidates: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct TreeModel {
    pub paths: Vec<String>,
    pub blob_ids: Vec<String>,
    pub grammars: Vec<String>,
    pub defs: Vec<TreeDef>,
    pub names: Vec<String>,
    /// Two `u32`s per name: start and end into [`Self::name_defs`].
    pub name_range: Vec<u32>,
    pub name_defs: Vec<u32>,
    pub calls: Vec<TreeCall>,
}

pub struct TreeInput<'a> {
    pub path: &'a str,
    pub blob_id: &'a str,
    pub grammar: &'a str,
    pub file: &'a PackedFile,
}

pub fn build(inputs: &[TreeInput<'_>]) -> TreeModel {
    let mut paths = Vec::new();
    let mut blob_ids = Vec::new();
    let mut grammars = Vec::new();
    let mut defs = Vec::new();
    let mut owned: Vec<std::collections::BTreeMap<String, Vec<u32>>> = Vec::new();
    for input in inputs {
        let path_index = u32::try_from(paths.len()).unwrap_or(u32::MAX);
        paths.push(input.path.to_owned());
        blob_ids.push(input.blob_id.to_owned());
        grammars.push(input.grammar.to_owned());
        let mut by_name: std::collections::BTreeMap<String, Vec<u32>> =
            std::collections::BTreeMap::new();
        for (index, symbol) in input.file.symbols.iter().enumerate() {
            if symbol.kind == KIND_VAR {
                continue;
            }
            let id = u32::try_from(index).unwrap_or(NONE);
            let Some(Focus::Symbol { .. }) = symbol_focus(input.file, id) else {
                continue;
            };
            let name = input
                .file
                .strings
                .get(symbol.name as usize)
                .cloned()
                .unwrap_or_else(|| "_".to_owned());
            let symbol_text = match symbol_focus(input.file, id) {
                Some(Focus::Symbol { segments }) => format_symbol(&segments),
                _ => continue,
            };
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
    let mut names = Vec::new();
    let mut name_defs = Vec::new();
    let mut name_range = Vec::new();
    let mut merged: std::collections::BTreeMap<String, Vec<u32>> =
        std::collections::BTreeMap::new();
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
    let mut calls = Vec::new();
    for (path_index, input) in inputs.iter().enumerate() {
        let path_index = u32::try_from(path_index).unwrap_or(u32::MAX);
        for site in &input.file.sites {
            if site.ref_kind != REF_CALL {
                continue;
            }
            let name = input
                .file
                .strings
                .get(site.name as usize)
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
            let (target, candidates) = if site.target != NONE {
                let locator = locator(input.path, input.file, site.target);
                (locator, Vec::new())
            } else {
                cross_file(
                    &names,
                    &name_range,
                    &name_defs,
                    &defs,
                    &paths,
                    &name,
                    KIND_FN,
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
            });
        }
    }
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

pub fn from_archived_bytes(bytes: &[u8]) -> Option<TreeModel> {
    let archived = rkyv::access::<ArchivedTreeModel, rkyv::rancor::Error>(bytes).ok()?;
    rkyv::deserialize::<TreeModel, rkyv::rancor::Error>(archived).ok()
}

pub fn lookup<'a>(model: &'a TreeModel, name: &str, kind: u8) -> Vec<&'a TreeDef> {
    let Some(index) = model.names.iter().position(|item| item == name) else {
        return Vec::new();
    };
    let start = model.name_range[index * 2] as usize;
    let end = model.name_range[index * 2 + 1] as usize;
    model.name_defs[start..end]
        .iter()
        .filter_map(|id| model.defs.get(*id as usize))
        .filter(|def| def.kind == kind)
        .collect()
}

fn cross_file(
    names: &[String],
    name_range: &[u32],
    name_defs: &[u32],
    defs: &[TreeDef],
    paths: &[String],
    name: &str,
    kind: u8,
) -> (String, Vec<String>) {
    let Some(index) = names.iter().position(|item| item == name) else {
        return (String::new(), Vec::new());
    };
    let start = name_range[index * 2] as usize;
    let end = name_range[index * 2 + 1] as usize;
    let hits: Vec<&TreeDef> = name_defs[start..end]
        .iter()
        .filter_map(|id| defs.get(*id as usize))
        .filter(|def| def.kind == kind)
        .collect();
    let locators: Vec<String> = hits
        .iter()
        .map(|def| format!("{}{}", paths[def.path_index as usize], def.symbol))
        .collect();
    if locators.len() == 1 {
        (locators[0].clone(), Vec::new())
    } else {
        (String::new(), locators)
    }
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
        out.push_str(&crate::model::encode_name(&segment.name));
        out.push_str(&format!("@b{}", segment.byte));
    }
    out
}
