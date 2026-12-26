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
