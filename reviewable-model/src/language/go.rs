//! Go definitions.
//!
//! A method's parent is its receiver type, not the enclosing function. A
//! selector name is a field use. The call itself is still a call reference.

use tree_sitter::Node;

use super::Binding;
use super::Container;
use super::Definition;
use super::Language;
use super::NameUse;
use super::Parent;
use super::Scope;
use super::SymbolName;
use super::named_container;
use super::syntax;
use super::unnamed_function;
use crate::model::KIND_CONST;
use crate::model::KIND_FIELD;
use crate::model::KIND_FN;
use crate::model::KIND_IFACE;
use crate::model::KIND_STRUCT;
use crate::model::KIND_TYPE;
use crate::model::KIND_VAR;
use crate::model::ROLE_CLOSURE;
use crate::model::ROLE_ITEM;
use crate::model::ROLE_LOCAL;
use crate::model::ROLE_METHOD;
use crate::model::ROLE_PARAM;

/// Tree-sitter language definition for Go.
#[derive(Debug)]
pub struct Go;

/// Singleton Go language module.
pub static LANGUAGE: Go = Go;

impl Language for Go {
    fn id(&self) -> &'static str {
        "go"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["go"]
    }

    fn grammar(&self) -> tree_sitter::Language {
        tree_sitter_go::LANGUAGE.into()
    }

    fn highlight_query(&self) -> Option<&'static str> {
        Some(tree_sitter_go::HIGHLIGHTS_QUERY)
    }

    fn define<'a>(&self, node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
        match node.kind() {
            "function_declaration" => named_container(KIND_FN, ROLE_ITEM, node),
            "method_declaration" => method(node),
            "func_literal" => Some(unnamed_function(ROLE_CLOSURE)),
            "type_spec" => type_spec(node),
            "field_declaration" => named_container(KIND_FIELD, ROLE_ITEM, node),
            "parameter_declaration" | "short_var_declaration" | "var_spec" | "const_spec" => {
                binding(node, scope)
            }
            "range_clause" => range_bindings(node),
            _ => None,
        }
    }

    fn refine_sites(&self, file: &mut crate::model::PackedFile, root: Node<'_>, src: &str) {
        for index in 0..file.sites.len() {
            if let Some(id) = factory_method(file, &file.sites[index], root, src) {
                file.sites[index].constrain(id);
            }
        }
    }

    fn is_write_node(&self, kind: &str) -> bool {
        kind == "range_clause" || syntax::is_write_node(kind)
    }

    fn name_use(&self, node: Node<'_>) -> Option<NameUse> {
        if node.kind() == "type_identifier" && node.parent()?.kind() == "qualified_type" {
            return Some(NameUse::QualifiedType);
        }
        if node.kind() == "field_identifier" {
            // Selectors are `selector_expression`, not `field_expression`, so a
            // method call's name stays a field use. The call reference is separate.
            Some(syntax::dotted_name_use(node, "field_expression", "field"))
        } else {
            None
        }
    }
}

fn method(node: Node<'_>) -> Option<Definition<'_>> {
    let name = SymbolName::Node(node.child_by_field_name("name")?);
    Some(Definition::Container(Container {
        kind: KIND_FN,
        role: ROLE_METHOD,
        name,
        needs_body: false,
        allow_nobody: true,
        parent: Parent::Receiver(receiver_ident(node)),
    }))
}

fn receiver_ident(node: Node<'_>) -> Option<Node<'_>> {
    let recv = node.child_by_field_name("receiver")?;
    let param = (0..recv.named_child_count())
        .find_map(|index| recv.named_child(u32::try_from(index).unwrap_or(0)))?;
    let ty = param.child_by_field_name("type").unwrap_or(param);
    syntax::first_type_ident(ty)
}

fn type_spec(node: Node<'_>) -> Option<Definition<'_>> {
    let ty = node.child_by_field_name("type")?;
    let kind = match ty.kind() {
        "struct_type" => KIND_STRUCT,
        "interface_type" => KIND_IFACE,
        _ => KIND_TYPE,
    };
    named_container(kind, ROLE_ITEM, node)
}

fn binding<'a>(node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
    let names = declared_names(node);
    if names.is_empty() {
        return None;
    }
    // A local var spec can copy a surrounding range variable of the same
    // name. The new declaration only takes effect after the whole spec.
    if node.kind() == "var_spec" && scope.in_function() {
        return Some(Definition::Binding(Binding::Pattern {
            names: names
                .into_iter()
                .map(|n| (n, syntax::end_byte(n)))
                .collect(),
            scope: syntax::end_byte(node)..scope.scope_end,
        }));
    }
    let (kind, role) = if node.kind() == "const_spec" && !scope.in_function() {
        (KIND_CONST, ROLE_ITEM)
    } else if node.kind() == "parameter_declaration" {
        (KIND_VAR, ROLE_PARAM)
    } else {
        (KIND_VAR, ROLE_LOCAL)
    };
    Some(Definition::Binding(Binding::Names {
        kind,
        role,
        names,
        scope_is_node: false,
    }))
}

fn range_bindings(clause: Node<'_>) -> Option<Definition<'_>> {
    let mut cursor = clause.walk();
    if !clause
        .children(&mut cursor)
        .any(|child| child.kind() == ":=")
    {
        return None;
    }
    let body = clause.parent()?.child_by_field_name("body")?;
    let left = clause.child_by_field_name("left")?;
    let mut cursor = left.walk();
    let names = left
        .named_children(&mut cursor)
        .filter(|n| n.kind() == "identifier");
    syntax::loop_bindings(names, body, body)
}

fn declared_names(node: Node<'_>) -> Vec<Node<'_>> {
    let mut out = Vec::new();
    if let Some(name) = node
        .child_by_field_name("name")
        .or_else(|| node.child_by_field_name("declarator"))
        .or_else(|| node.child_by_field_name("left"))
        .or_else(|| node.child_by_field_name("pattern"))
    {
        if node.kind() == "parameter_declaration" {
            syntax::declarator_names(name, &mut out);
        } else {
            syntax::collect_idents(name, &mut out, 0);
        }
        return out;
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
        if matches!(child.kind(), "variable_declarator" | "init_declarator") {
            if let Some(name) = child
                .child_by_field_name("name")
                .or_else(|| child.child_by_field_name("declarator"))
            {
                syntax::declarator_names(name, &mut out);
            }
            continue;
        }
        syntax::collect_idents(child, &mut out, 0);
    }
    out
}

use crate::model::{
    CALL_METHOD, NONE, PackedFile, PackedSite, REF_CALL, idx, name_hits, resolve_kept,
};

// Only follow a single short declaration with one local function result.
// Imported types, multi-value returns and ambiguous methods need gopls.
fn factory_method(file: &PackedFile, site: &PackedSite, root: Node<'_>, src: &str) -> Option<u32> {
    if site.ref_kind != REF_CALL || site.form != CALL_METHOD || site.qualifier == NONE {
        return None;
    }
    let receiver = syntax::receiver_binding(file, site.qualifier, site.start)?;
    let name = syntax::node_at(root, file.symbols[idx(receiver)].name_byte)?;
    let left = name.parent()?;
    let decl = left.parent()?;
    if left.named_child_count() != 1
        || decl.kind() != "short_var_declaration"
        || decl.end_byte() > idx(site.start)
    {
        return None;
    }
    let right = decl.child_by_field_name("right")?;
    let call = right.named_child(0)?;
    if right.named_child_count() != 1 || call.kind() != "call_expression" {
        return None;
    }
    let function = call.child_by_field_name("function")?;
    if function.kind() != "identifier" {
        return None;
    }
    let interned = |node: Node<'_>| {
        let text = syntax::node_text(node, src)?;
        u32::try_from(file.strings.iter().position(|s| s == text)?).ok()
    };
    let function_name = interned(function)?;
    if syntax::receiver_binding(
        file,
        function_name,
        u32::try_from(function.start_byte()).ok()?,
    )
    .is_some()
    {
        return Some(NONE);
    }
    let factory = resolve_kept(file, function_name, site.start, |sym| {
        sym.kind == KIND_FN && sym.parent == NONE
    })
    .unique()?;
    let function = syntax::node_at(root, file.symbols[idx(factory)].name_byte)?.parent()?;
    let mut result = function.child_by_field_name("result")?;
    if result.kind() == "pointer_type" {
        result = result.named_child(0)?;
    }
    if result.kind() != "type_identifier" {
        return None;
    }
    let owner = resolve_kept(file, interned(result)?, site.start, |s| {
        matches!(s.kind, KIND_STRUCT | KIND_TYPE)
    })
    .unique()?;
    let mut methods = name_hits(file, site.name).iter().filter_map(|&(_, id)| {
        let symbol = &file.symbols[idx(id)];
        (symbol.parent == owner && symbol.role == ROLE_METHOD).then_some(id)
    });
    let id = methods.next()?;
    methods.next().is_none().then_some(id)
}
