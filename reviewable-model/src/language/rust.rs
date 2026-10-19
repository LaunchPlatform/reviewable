//! Rust definitions: items, impl labels, modules, and field calls.

use tree_sitter::Node;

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
use crate::model::KIND_ENUM;
use crate::model::KIND_FIELD;
use crate::model::KIND_FN;
use crate::model::KIND_IMPL;
use crate::model::KIND_MACRO;
use crate::model::KIND_MOD;
use crate::model::KIND_STRUCT;
use crate::model::KIND_TRAIT;
use crate::model::KIND_TYPE;
use crate::model::KIND_UNION;
use crate::model::KIND_VAR;
use crate::model::ROLE_ITEM;
use crate::model::ROLE_LOCAL;
use crate::model::ROLE_PARAM;
use crate::model::ROLE_VARIANT;

pub struct Rust;

pub static LANGUAGE: Rust = Rust;

impl Language for Rust {
    fn id(&self) -> &'static str {
        "rust"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["rs"]
    }

    fn grammar(&self) -> tree_sitter::Language {
        tree_sitter_rust::LANGUAGE.into()
    }

    fn highlight_query(&self) -> Option<&'static str> {
        Some(tree_sitter_rust::HIGHLIGHTS_QUERY)
    }

    fn define<'a>(&self, node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
        match node.kind() {
            "function_item" | "function_signature_item" => {
                named_container(KIND_FN, ROLE_ITEM, node)
            }
            "struct_item" => named_container(KIND_STRUCT, ROLE_ITEM, node),
            "enum_item" => named_container(KIND_ENUM, ROLE_ITEM, node),
            "union_item" => named_container(KIND_UNION, ROLE_ITEM, node),
            "trait_item" => named_container(KIND_TRAIT, ROLE_ITEM, node),
            "impl_item" => Some(impl_item(node, scope.src)),
            "type_item" => named_container(KIND_TYPE, ROLE_ITEM, node),
            "mod_item" => named_container(KIND_MOD, ROLE_ITEM, node),
            "enum_variant" => named_container(KIND_FIELD, ROLE_VARIANT, node),
            "field_declaration" => named_container(KIND_FIELD, ROLE_ITEM, node),
            "const_item" | "static_item" => named_container(KIND_CONST, ROLE_ITEM, node),
            "macro_definition" => named_container(KIND_MACRO, ROLE_ITEM, node),
            "closure_expression" => Some(unnamed_function(crate::model::ROLE_CLOSURE)),
            "let_declaration" | "parameter" | "for_expression" => binding(node),
            _ => None,
        }
    }

    fn name_use(&self, node: Node<'_>) -> Option<NameUse> {
        if node.kind() == "field_identifier" {
            Some(syntax::dotted_name_use(node, "field_expression", "field"))
        } else {
            None
        }
    }
}

fn impl_item<'a>(node: Node<'a>, src: &str) -> Definition<'a> {
    let at = node
        .child_by_field_name("type")
        .and_then(syntax::first_type_ident)
        .unwrap_or(node);
    let ty = node
        .child_by_field_name("type")
        .and_then(|child| syntax::node_text(child, src))
        .unwrap_or("_");
    let tr = node
        .child_by_field_name("trait")
        .and_then(|child| syntax::node_text(child, src));
    let label = match tr {
        Some(tr) => format!("{} for {}", syntax::collapse(tr), syntax::collapse(ty)),
        None => syntax::collapse(ty),
    };
    let text = if label.chars().count() > 120 {
        label.chars().take(120).collect()
    } else {
        label
    };
    Definition::Container(Container {
        kind: KIND_IMPL,
        role: ROLE_ITEM,
        name: SymbolName::Label { text, at },
        needs_body: false,
        allow_nobody: true,
        parent: Parent::Enclosing,
    })
}

fn binding<'a>(node: Node<'a>) -> Option<Definition<'a>> {
    let mut names = Vec::new();
    syntax::pattern_names(node, &mut names);
    if names.is_empty() {
        return None;
    }
    let role = if node.kind() == "parameter" {
        ROLE_PARAM
    } else {
        ROLE_LOCAL
    };
    Some(Definition::Binding(super::Binding::Names {
        kind: KIND_VAR,
        role,
        names,
        scope_is_node: node.kind() == "for_expression",
    }))
}
