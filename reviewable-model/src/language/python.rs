//! Python definitions.
//!
//! Class-body assignments and `self` / `cls` attributes are fields. The same
//! assignment inside a method is a variable. `self` and `cls` are not bindings.
//!
//! A suite is not a scope. `if`, `else`, `for`, and `try` do not bind a name
//! for that branch only. The first assignment in a function binds the name for
//! the whole function, and a later assignment, including one in an `else`
//! branch, is a write of that same variable. `global` and `nonlocal` are not
//! modeled, so an assignment under one is still a local.

use tree_sitter::Node;

use super::Binding;
use super::Definition;
use super::Language;
use super::NameUse;
use super::Scope;
use super::named_container;
use super::syntax;
use crate::model::KIND_CLASS;
use crate::model::KIND_FIELD;
use crate::model::KIND_FN;
use crate::model::KIND_VAR;
use crate::model::ROLE_ITEM;
use crate::model::ROLE_LOCAL;
use crate::model::ROLE_PARAM;
use crate::model::idx;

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

    fn highlight_query(&self) -> Option<&'static str> {
        Some(tree_sitter_python::HIGHLIGHTS_QUERY)
    }

    fn is_block(&self, _kind: &str) -> bool {
        // Tree-sitter names a Python suite `block`, the same kind as a Rust
        // block. Narrowing `scope_end` there would end an `else` assignment at
        // the branch, so the name would not be the function's variable.
        false
    }

    fn is_write_node(&self, kind: &str) -> bool {
        // A `for` target stores into the name. A name already bound in this
        // function is that write, not a second variable.
        syntax::is_write_node(kind) || kind == "for_statement"
    }

    fn is_binding_write(&self, node: Node<'_>) -> bool {
        is_with_alias(node)
    }

    fn define<'a>(&self, node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
        match node.kind() {
            "function_definition" => named_container(KIND_FN, ROLE_ITEM, node),
            "class_definition" => named_container(KIND_CLASS, ROLE_ITEM, node),
            "assignment" | "annotated_assignment" => assignment(node, scope),
            "as_pattern_target" => {
                let name = with_alias(node)?;
                if scope.container_kind == Some(KIND_CLASS) {
                    if bound_in_container(scope, name, KIND_FIELD) {
                        return None;
                    }
                    return Some(Definition::Binding(Binding::Field {
                        name,
                        parent: scope.container,
                    }));
                }
                if already_bound(scope, name) {
                    return None;
                }
                // A scoped pattern keeps the alias visible after the suite but
                // prevents same-file fallback in unrelated functions.
                let end = syntax::end_byte(name);
                Some(Definition::Binding(Binding::Pattern {
                    names: vec![(name, end)],
                    scope: end..scope.scope_end,
                }))
            }
            "parameters" => {
                let mut names = Vec::new();
                syntax::parameter_list_names(node, &mut names);
                names_binding(names, ROLE_PARAM, BindingScope::Block)
            }
            "for_statement" => {
                let mut names = Vec::new();
                syntax::pattern_names(node, &mut names);
                names_binding(unbound(names, scope), ROLE_LOCAL, loop_scope(scope))
            }
            _ => None,
        }
    }

    fn name_use(&self, node: Node<'_>) -> Option<NameUse> {
        if node.kind() != "identifier" {
            return None;
        }
        if is_with_alias(node) {
            let mut ancestor = node.parent();
            while let Some(owner) = ancestor {
                match owner.kind() {
                    "class_definition" => return Some(NameUse::Field),
                    "function_definition" => return None,
                    _ => ancestor = owner.parent(),
                }
            }
            return None;
        }
        let parent = node.parent()?;
        // Python uses ordinary identifier nodes in annotations, including
        // union arms. Stop at attributes, calls and other value expressions.
        let mut context = parent;
        while matches!(
            context.kind(),
            "binary_operator" | "parenthesized_expression"
        ) {
            context = context.parent()?;
        }
        if context.kind() == "type" {
            return Some(NameUse::Annotation);
        }
        if parent.kind() == "keyword_argument" && syntax::named_child(parent, "name", node) {
            return Some(NameUse::Label);
        }
        if parent.kind() != "attribute" || !syntax::named_child(parent, "attribute", node) {
            return None;
        }
        Some(if syntax::is_call_target(parent) {
            NameUse::Method
        } else {
            NameUse::Field
        })
    }

    fn refine_sites(&self, file: &mut crate::model::PackedFile, _: Node<'_>, _: &str) {
        for i in 0..file.sites.len() {
            let site = file.sites[i];
            if site.ref_kind == crate::model::REF_TYPE
                && !site.constrained()
                && let Some(id) = syntax::receiver_binding(file, site.name, site.start)
            {
                file.sites[i].constrain(id);
            }
        }
    }

    fn ignored_binding(&self, name: &str) -> bool {
        name == "self" || name == "cls"
    }
}

/// Only a plain name in a with item. Exception aliases have a shorter
/// lifetime, and storing through an attribute does not bind its receiver.
fn with_alias(target: Node<'_>) -> Option<Node<'_>> {
    if target.kind() != "as_pattern_target" || target.parent()?.parent()?.kind() != "with_item" {
        return None;
    }
    let mut name = target.named_child(0)?;
    while name.kind() == "parenthesized_expression" {
        name = name.named_child(0)?;
    }
    (name.kind() == "identifier").then_some(name)
}

fn is_with_alias(node: Node<'_>) -> bool {
    let mut parent = node.parent();
    while let Some(wrapper) = parent.filter(|p| p.kind() == "parenthesized_expression") {
        parent = wrapper.parent();
    }
    parent.and_then(with_alias) == Some(node)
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
    names_binding(unbound(names, scope), ROLE_LOCAL, BindingScope::Block)
}

/// A class-body loop stays with the `for` statement. A function or module loop
/// binds through the enclosing scope, which is the function or the file.
fn loop_scope(scope: &Scope<'_>) -> BindingScope {
    if scope.container_kind == Some(KIND_CLASS) {
        BindingScope::Node
    } else {
        BindingScope::Block
    }
}

/// Names that do not already have a variable in this container.
///
/// The ones left out are walked as writes of the existing variable. A nested
/// function has its own container, so its assignment is a new local.
fn unbound<'a>(names: Vec<Node<'a>>, scope: &Scope<'_>) -> Vec<Node<'a>> {
    names
        .into_iter()
        .filter(|name| !already_bound(scope, *name))
        .collect()
}

fn already_bound(scope: &Scope<'_>, name: Node<'_>) -> bool {
    bound_in_container(scope, name, KIND_VAR)
}

fn bound_in_container(scope: &Scope<'_>, name: Node<'_>, kind: u8) -> bool {
    let Some(text) = syntax::node_text(name, scope.src) else {
        return false;
    };
    scope.symbols.iter().any(|symbol| {
        symbol.kind == kind
            && symbol.parent == scope.container
            && scope
                .strings
                .get(idx(symbol.name))
                .is_some_and(|existing| existing == text)
    })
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
