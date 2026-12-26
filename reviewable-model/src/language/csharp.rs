//! C# methods, fields, properties and local declarations.
use tree_sitter::Node;

use super::{Definition, Language, NameUse, Scope, binding, named_container, syntax};
use crate::model::{
    KIND_CLASS, KIND_ENUM, KIND_FIELD, KIND_FN, KIND_IFACE, KIND_MOD, KIND_STRUCT, KIND_VAR,
    ROLE_CONSTRUCTOR, ROLE_ITEM, ROLE_LOCAL, ROLE_METHOD, ROLE_NESTED, ROLE_PARAM,
};

pub(super) struct CSharp;
pub(super) static LANGUAGE: CSharp = CSharp;

impl Language for CSharp {
    fn id(&self) -> &'static str {
        "csharp"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["cs"]
    }
    fn grammar(&self) -> tree_sitter::Language {
        tree_sitter_c_sharp::LANGUAGE.into()
    }
    fn highlight_query(&self) -> Option<&'static str> {
        Some(tree_sitter_c_sharp::HIGHLIGHTS_QUERY)
    }
    fn is_call_node(&self, kind: &str) -> bool {
        kind == "invocation_expression"
    }
    fn is_path_node(&self, kind: &str) -> bool {
        matches!(
            kind,
            "member_access_expression" | "member_binding_expression"
        ) || syntax::is_path_node(kind)
    }
    fn is_import_node(&self, kind: &str) -> bool {
        kind == "using_directive"
    }

    fn name_use(&self, node: Node<'_>) -> Option<NameUse> {
        let parent = node.parent()?;
        if !matches!(
            parent.kind(),
            "member_access_expression" | "member_binding_expression"
        ) || !syntax::named_child(parent, "name", node)
        {
            return None;
        }
        Some(
            if parent.parent().is_some_and(|call| {
                call.kind() == "invocation_expression"
                    && syntax::named_child(call, "function", parent)
            }) {
                NameUse::Method
            } else {
                NameUse::Field
            },
        )
    }

    fn define<'a>(&self, node: Node<'a>, _scope: &Scope<'_>) -> Option<Definition<'a>> {
        let (kind, role) = match node.kind() {
            "namespace_declaration" => (KIND_MOD, ROLE_ITEM),
            "class_declaration" | "record_declaration" => (KIND_CLASS, ROLE_ITEM),
            "struct_declaration" => (KIND_STRUCT, ROLE_ITEM),
            "enum_declaration" => (KIND_ENUM, ROLE_ITEM),
            "interface_declaration" => (KIND_IFACE, ROLE_ITEM),
            "method_declaration" => (KIND_FN, ROLE_METHOD),
            "constructor_declaration" => (KIND_FN, ROLE_CONSTRUCTOR),
            "local_function_statement" => (KIND_FN, ROLE_NESTED),
            "property_declaration" | "enum_member_declaration" => (KIND_FIELD, ROLE_ITEM),
            "foreach_statement" => {
                let name = node.child_by_field_name("left")?;
                if name.kind() != "identifier" {
                    return None;
                }
                let body = node.child_by_field_name("body")?;
                return syntax::loop_bindings([name], body, body);
            }
            "parameter" => {
                return Some(binding(
                    KIND_VAR,
                    ROLE_PARAM,
                    node.child_by_field_name("name")?,
                ));
            }
            "variable_declarator" => {
                let name = node.child_by_field_name("name")?;
                return Some(if node.parent()?.parent()?.kind() == "field_declaration" {
                    binding(KIND_FIELD, ROLE_ITEM, name)
                } else {
                    binding(KIND_VAR, ROLE_LOCAL, name)
                });
            }
            _ => return None,
        };
        named_container(kind, role, node)
    }
}
