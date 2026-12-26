//! Java definitions.
//!
//! Overloads share a parent and stay distinct symbols because each method
//! keeps its own name byte. The walker does not merge them by simple name.

use tree_sitter::Node;

use super::Binding;
use super::Definition;
use super::Language;
use super::NameUse;
use super::Scope;
use super::named_container;
use super::syntax;
use crate::model::KIND_CLASS;
use crate::model::KIND_ENUM;
use crate::model::KIND_FIELD;
use crate::model::KIND_FN;
use crate::model::KIND_IFACE;
use crate::model::KIND_VAR;
use crate::model::ROLE_CONSTRUCTOR;
use crate::model::ROLE_ITEM;
use crate::model::ROLE_LOCAL;
use crate::model::ROLE_METHOD;
use crate::model::ROLE_PARAM;
use crate::model::ROLE_VARIANT;

/// Tree-sitter language definition for Java.
#[derive(Debug)]
pub struct Java;

/// Singleton Java language module.
pub static LANGUAGE: Java = Java;

impl Language for Java {
    fn id(&self) -> &'static str {
        "java"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["java"]
    }

    fn grammar(&self) -> tree_sitter::Language {
        tree_sitter_java::LANGUAGE.into()
    }

    fn highlight_query(&self) -> Option<&'static str> {
        Some(tree_sitter_java::HIGHLIGHTS_QUERY)
    }

    fn refine_sites(&self, file: &mut crate::model::PackedFile, root: Node<'_>, src: &str) {
        for index in 0..file.sites.len() {
            let site = file.sites[index];
            match local_target(file, &site, root, src) {
                Some(ResolvedId::Unique(id)) => file.sites[index].constrain(id),
                Some(ResolvedId::Candidates(ids)) => {
                    file.sites[index].mark_overloaded();
                    file.overloads
                        .extend(ids.into_iter().take(9).map(|id| (site.start, id)));
                }
                _ => {}
            }
        }
    }

    fn name_use(&self, node: Node<'_>) -> Option<NameUse> {
        let parent = node.parent()?;
        match parent.kind() {
            "field_access" if syntax::named_child(parent, "field", node) => Some(NameUse::Field),
            "method_invocation" if syntax::named_child(parent, "name", node) => {
                Some(NameUse::Method)
            }
            _ => None,
        }
    }

    fn define<'a>(&self, node: Node<'a>, _scope: &Scope<'_>) -> Option<Definition<'a>> {
        match node.kind() {
            "class_declaration" | "record_declaration" => {
                named_container(KIND_CLASS, ROLE_ITEM, node)
            }
            "interface_declaration" | "annotation_type_declaration" => {
                named_container(KIND_IFACE, ROLE_ITEM, node)
            }
            "enum_declaration" => named_container(KIND_ENUM, ROLE_ITEM, node),
            "method_declaration" => named_container(KIND_FN, ROLE_METHOD, node),
            "constructor_declaration" => named_container(KIND_FN, ROLE_CONSTRUCTOR, node),
            "enum_constant" => named_container(KIND_FIELD, ROLE_VARIANT, node),
            "enhanced_for_statement" => {
                let name = node.child_by_field_name("name")?;
                let body = node.child_by_field_name("body")?;
                syntax::loop_bindings([name], body, node)
            }
            "formal_parameter" | "spread_parameter" => names(node, KIND_VAR, ROLE_PARAM),
            "local_variable_declaration" | "lambda_expression" => names(node, KIND_VAR, ROLE_LOCAL),
            "field_declaration" => names(node, KIND_FIELD, ROLE_ITEM),
            _ => None,
        }
    }
}

fn names(node: Node<'_>, kind: u8, role: u8) -> Option<Definition<'_>> {
    let mut found = Vec::new();
    collect(node, &mut found);
    if found.is_empty() {
        None
    } else {
        Some(Definition::Binding(Binding::Names {
            kind,
            role,
            names: found,
            scope_is_node: false,
        }))
    }
}

fn collect<'a>(node: Node<'a>, out: &mut Vec<Node<'a>>) {
    match node.kind() {
        "lambda_expression" => {
            if let Some(params) = node.child_by_field_name("parameters") {
                if params.kind() == "formal_parameters" {
                    syntax::parameter_list_names(params, out);
                } else {
                    collect(params, out);
                }
            }
        }
        "formal_parameters" => syntax::parameter_list_names(node, out),
        "local_variable_declaration" | "field_declaration" => {
            let count = node.named_child_count();
            for index in 0..count {
                if let Some(child) = node.named_child(u32::try_from(index).unwrap_or(0))
                    && child.kind() == "variable_declarator"
                    && let Some(name) = child.child_by_field_name("name")
                {
                    syntax::collect_idents(name, out, 0);
                }
            }
        }
        "formal_parameter" | "spread_parameter" => {
            if let Some(name) = node
                .child_by_field_name("name")
                .or_else(|| node.child_by_field_name("declarator"))
                .or_else(|| node.child_by_field_name("left"))
                .or_else(|| node.child_by_field_name("pattern"))
            {
                syntax::collect_idents(name, out, 0);
                return;
            }
            let count = node.named_child_count();
            for index in 0..count {
                let Some(child) = node.named_child(u32::try_from(index).unwrap_or(0)) else {
                    continue;
                };
                if matches!(
                    child.kind(),
                    "type_identifier"
                        | "primitive_type"
                        | "sized_type_specifier"
                        | "type"
                        | "struct_specifier"
                        | "enum_specifier"
                        | "union_specifier"
                ) {
                    continue;
                }
                syntax::collect_idents(child, out, 0);
            }
        }
        _ => {}
    }
}

use crate::model::{
    PackedFile, PackedSite, REF_CALL, REF_READ, REF_WRITE, ResolvedId, idx, name_hits, resolve_kept,
};

use super::syntax::node_at;
fn owner(file: &PackedFile, mut id: u32) -> Option<u32> {
    while let Some(sym) = file.symbols.get(idx(id)) {
        if matches!(sym.kind, KIND_CLASS | KIND_ENUM | KIND_IFACE) {
            return Some(id);
        }
        id = sym.parent;
    }
    None
}

// Follow a simple local or parameter declaration, never guess a type from a
// call chain. A qualified or generic type requires a semantic provider.
fn declared_owner(file: &PackedFile, root: Node<'_>, object: Node<'_>, src: &str) -> Option<u32> {
    let name = object.utf8_text(src.as_bytes()).ok()?;
    let name_id = u32::try_from(file.strings.iter().position(|s| s == name)?).ok()?;
    let byte = u32::try_from(object.start_byte()).ok()?;
    let binding = syntax::receiver_binding(file, name_id, byte)?;
    let mut decl = node_at(root, file.symbols[idx(binding)].name_byte)?.parent()?;
    if decl.kind() == "variable_declarator" {
        decl = decl.parent()?;
    }
    let ty = decl.child_by_field_name("type")?;
    if ty.kind() != "type_identifier" {
        return None;
    }
    let text = ty.utf8_text(src.as_bytes()).ok()?;
    let id = u32::try_from(file.strings.iter().position(|s| s == text)?).ok()?;
    resolve_kept(file, id, byte, |s| {
        matches!(s.kind, KIND_CLASS | KIND_ENUM | KIND_IFACE)
    })
    .unique()
}

fn local_target(
    file: &PackedFile,
    site: &PackedSite,
    root: Node<'_>,
    src: &str,
) -> Option<ResolvedId> {
    if !matches!(site.ref_kind, REF_CALL | REF_WRITE | REF_READ) {
        return None;
    }
    let calling = site.ref_kind == REF_CALL;
    let kind = if calling { KIND_FN } else { KIND_FIELD };
    let hits = name_hits(file, site.name);
    if !hits
        .iter()
        .any(|&(_, id)| file.symbols[idx(id)].kind == kind)
    {
        return None;
    }
    let parent = node_at(root, site.start)?.parent()?;
    let object = match parent.kind() {
        "field_access" if parent.child_by_field_name("field")?.start_byte() == idx(site.start) => {
            parent.child_by_field_name("object")
        }
        "method_invocation" if calling => parent.child_by_field_name("object"),
        "field_access" | "method_invocation"
            if parent.child_by_field_name("object")?.start_byte() != idx(site.start) =>
        {
            return None;
        }
        _ => None,
    };
    let owner = match object {
        Some(obj) if obj.kind() != "this" => declared_owner(file, root, obj, src)?,
        _ => owner(file, site.origin)?,
    };
    if object.is_none()
        && !calling
        && hits.iter().any(|&(_, id)| {
            let s = &file.symbols[idx(id)];
            s.kind == KIND_VAR && s.scope_start <= site.start && site.start < s.scope_end
        })
    {
        return None;
    }
    let mut members = hits.iter().filter_map(|&(_, id)| {
        let s = &file.symbols[idx(id)];
        (s.parent == owner && s.kind == kind).then_some(id)
    });
    if !calling {
        let id = members.next()?;
        return members.next().is_none().then_some(ResolvedId::Unique(id));
    }
    let args = parent.child_by_field_name("arguments")?;
    let arity = count_arguments(args);
    // Fixed-arity overloads precede variable-arity invocation. Keep a tie
    // unresolved when only argument types could distinguish the methods.
    let mut exact = Vec::new();
    let mut variadic = Vec::new();
    for id in members {
        let decl = node_at(root, file.symbols[idx(id)].name_byte)?.parent()?;
        let params = decl.child_by_field_name("parameters")?;
        let count = count_arguments(params);
        if params
            .named_children(&mut params.walk())
            .any(|n| n.kind() == "spread_parameter")
        {
            if count <= arity + 1 {
                variadic.push(id);
            }
        } else if count == arity {
            exact.push(id);
        }
    }
    let matches = if exact.is_empty() { variadic } else { exact };
    match matches.as_slice() {
        [] => None,
        [id] => Some(ResolvedId::Unique(*id)),
        _ => Some(ResolvedId::Candidates(matches)),
    }
}

fn count_arguments(node: Node<'_>) -> usize {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|n| !n.is_extra())
        .count()
}
