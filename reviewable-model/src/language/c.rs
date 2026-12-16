//! C definitions.
//!
//! A function definition and a prototype are functions. A function pointer is
//! a variable. Locals parent to the function that declares them, so two
//! `length` bindings in different functions stay different addresses.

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
use crate::model::KIND_ENUM;
use crate::model::KIND_FN;
use crate::model::KIND_STRUCT;
use crate::model::KIND_TYPE;
use crate::model::KIND_UNION;
use crate::model::KIND_VAR;
use crate::model::ROLE_ITEM;
use crate::model::ROLE_LOCAL;
use crate::model::ROLE_PARAM;

/// Tree-sitter language definition for C.
#[derive(Debug)]
pub struct C;

/// Singleton C language module.
pub static LANGUAGE: C = C;

impl Language for C {
    fn id(&self) -> &'static str {
        "c"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["c", "h"]
    }

    fn grammar(&self) -> tree_sitter::Language {
        tree_sitter_c::LANGUAGE.into()
    }

    fn highlight_query(&self) -> Option<&'static str> {
        Some(tree_sitter_c::HIGHLIGHT_QUERY)
    }

    fn define<'a>(&self, node: Node<'a>, _scope: &Scope<'_>) -> Option<Definition<'a>> {
        match node.kind() {
            "function_definition" => function_definition(node),
            "struct_specifier" => {
                node.child_by_field_name("body")?;
                named_container(KIND_STRUCT, ROLE_ITEM, node)
            }
            "enum_specifier" => {
                node.child_by_field_name("body")?;
                named_container(KIND_ENUM, ROLE_ITEM, node)
            }
            "union_specifier" => {
                node.child_by_field_name("body")?;
                named_container(KIND_UNION, ROLE_ITEM, node)
            }
            "type_definition" => named_container(KIND_TYPE, ROLE_ITEM, node),
            "declaration" => declaration(node),
            "parameter_declaration" => {
                let mut names = Vec::new();
                if let Some(name) = node
                    .child_by_field_name("name")
                    .or_else(|| node.child_by_field_name("declarator"))
                    .or_else(|| node.child_by_field_name("left"))
                    .or_else(|| node.child_by_field_name("pattern"))
                {
                    syntax::declarator_names(name, &mut names);
                }
                if names.is_empty() {
                    None
                } else {
                    Some(Definition::Binding(Binding::Names {
                        kind: KIND_VAR,
                        role: ROLE_PARAM,
                        names,
                        scope_is_node: false,
                    }))
                }
            }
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

fn function_definition(node: Node<'_>) -> Option<Definition<'_>> {
    let name = function_name(node.child_by_field_name("declarator")?)?;
    Some(Definition::Container(Container {
        kind: KIND_FN,
        role: ROLE_ITEM,
        name: SymbolName::Node(name),
        needs_body: true,
        allow_nobody: false,
        parent: Parent::Enclosing,
    }))
}

fn declaration(node: Node<'_>) -> Option<Definition<'_>> {
    if let Some(name) = node
        .child_by_field_name("declarator")
        .and_then(function_name)
    {
        return Some(Definition::Container(Container {
            kind: KIND_FN,
            role: ROLE_ITEM,
            name: SymbolName::Node(name),
            needs_body: false,
            allow_nobody: true,
            parent: Parent::Enclosing,
        }));
    }
    let mut names = Vec::new();
    if let Some(declarator) = node.child_by_field_name("declarator") {
        syntax::declarator_names(declarator, &mut names);
    }
    if names.is_empty() {
        None
    } else {
        Some(Definition::Binding(Binding::Names {
            kind: KIND_VAR,
            role: ROLE_LOCAL,
            names,
            scope_is_node: false,
        }))
    }
}

fn function_name(decl: Node<'_>) -> Option<Node<'_>> {
    match decl.kind() {
        "function_declarator" => syntax::ident_under(decl.child_by_field_name("declarator")?),
        "parenthesized_declarator" | "attributed_declarator" => {
            function_name(decl.child_by_field_name("declarator")?)
        }
        // Function pointer declarators remain variables, not function definitions.
        _ => None,
    }
}
