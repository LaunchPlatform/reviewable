//! Python definitions.
//!
//! Class-body assignments and `self` / `cls` attributes are fields. The same
//! assignment inside a method is a variable. `self` and `cls` are not bindings.

use tree_sitter::Node;

use super::Binding;
use super::Definition;
use super::Language;
use super::NameUse;
use super::Scope;
use super::named_container;
use super::syntax;
use crate::model::KIND_CLASS;
use crate::model::KIND_FN;
use crate::model::KIND_VAR;
use crate::model::ROLE_ITEM;
use crate::model::ROLE_LOCAL;
use crate::model::ROLE_PARAM;

/// Tree-sitter language definition for Python.
#[derive(Debug)]
pub struct Python;

/// Singleton Python language module.
pub static LANGUAGE: Python = Python;

impl Language for Python {
    fn id(&self) -> &'static str {
        "python"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["py"]
    }

    fn grammar(&self) -> tree_sitter::Language {
        tree_sitter_python::LANGUAGE.into()
    }

    fn highlight_query(&self) -> &'static [&'static str] {
        const QUERIES: &[&str] = &[tree_sitter_python::HIGHLIGHTS_QUERY];
        QUERIES
    }

    fn define<'a>(&self, node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
        match node.kind() {
            "function_definition" => named_container(KIND_FN, ROLE_ITEM, node),
            "class_definition" => named_container(KIND_CLASS, ROLE_ITEM, node),
            "assignment" | "annotated_assignment" => assignment(node, scope),
            "parameters" => {
                let mut names = Vec::new();
                syntax::parameter_list_names(node, &mut names);
                names_binding(names, ROLE_PARAM, BindingScope::Block)
            }
            "for_statement" => {
                let mut names = Vec::new();
                syntax::pattern_names(node, &mut names);
                names_binding(names, ROLE_LOCAL, BindingScope::Node)
            }
            _ => None,
        }
    }

    fn name_use(&self, node: Node<'_>) -> Option<NameUse> {
        if node.kind() != "identifier" {
            return None;
        }
        let parent = node.parent()?;
        if parent.kind() != "attribute" || !syntax::named_child(parent, "attribute", node) {
            return None;
        }
        Some(if syntax::is_call_target(parent) {
            NameUse::Method
        } else {
            NameUse::Field
        })
    }

    fn ignored_binding(&self, name: &str) -> bool {
        name == "self" || name == "cls"
    }
}

fn assignment<'a>(node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
    let left = node.child_by_field_name("left")?;
    if left.kind() == "attribute" {
        let object = left.child_by_field_name("object")?;
        let text = syntax::node_text(object, scope.src)?;
        if text != "self" && text != "cls" {
            return None;
        }
        let attr = left.child_by_field_name("attribute")?;
        if !syntax::is_ident(attr.kind()) {
            return None;
        }
        let class_id = scope.enclosing(KIND_CLASS)?;
        return Some(Definition::Binding(Binding::Field {
            name: attr,
            parent: class_id,
        }));
    }
    if left.kind() == "identifier" && scope.container_kind == Some(KIND_CLASS) {
        return Some(Definition::Binding(Binding::Field {
            name: left,
            parent: scope.container,
        }));
    }
    if syntax::is_assign_target_skip(left.kind()) {
        return None;
    }
    let mut names = Vec::new();
    syntax::collect_idents(left, &mut names, 0);
    names_binding(names, ROLE_LOCAL, BindingScope::Block)
}

#[derive(Clone, Copy)]
enum BindingScope {
    Block,
    Node,
}

fn names_binding(names: Vec<Node<'_>>, role: u8, scope: BindingScope) -> Option<Definition<'_>> {
    if names.is_empty() {
        None
    } else {
        Some(Definition::Binding(Binding::Names {
            kind: KIND_VAR,
            role,
            names,
            scope_is_node: matches!(scope, BindingScope::Node),
        }))
    }
}
