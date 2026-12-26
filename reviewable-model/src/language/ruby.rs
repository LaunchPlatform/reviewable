//! Ruby explicit calls and lexical bindings. A bare identifier without an
//! argument list may be a local read or an implicit send.
use tree_sitter::Node;

use super::{Binding, Definition, Language, NameUse, Scope, binding, named_container, syntax};
use crate::model::{
    KIND_CLASS, KIND_CONST, KIND_FN, KIND_MOD, KIND_VAR, ROLE_ITEM, ROLE_LOCAL, ROLE_METHOD,
    ROLE_PARAM, idx,
};

pub(super) struct Ruby;
pub(super) static LANGUAGE: Ruby = Ruby;

impl Language for Ruby {
    fn id(&self) -> &'static str {
        "ruby"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["rb", "rake", "gemspec"]
    }
    fn grammar(&self) -> tree_sitter::Language {
        tree_sitter_ruby::LANGUAGE.into()
    }
    fn highlight_query(&self) -> Option<&'static str> {
        Some(tree_sitter_ruby::HIGHLIGHTS_QUERY)
    }
    fn is_block(&self, kind: &str) -> bool {
        kind == "do_block" || syntax::is_block(kind)
    }
    fn is_ident(&self, kind: &str) -> bool {
        matches!(kind, "identifier" | "constant" | "instance_variable")
    }
    fn is_type_ident(&self, kind: &str) -> bool {
        kind == "constant"
    }
    fn call_callee<'a>(&self, call: Node<'a>) -> Option<Node<'a>> {
        call.child_by_field_name("method")
    }

    fn name_use(&self, node: Node<'_>) -> Option<NameUse> {
        if node.kind() == "instance_variable" {
            return Some(NameUse::Field);
        }
        let parent = node.parent()?;
        (parent.kind() == "call"
            && parent.child_by_field_name("receiver").is_some()
            && syntax::named_child(parent, "method", node))
        .then_some(NameUse::Method)
    }

    fn define<'a>(&self, node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
        match node.kind() {
            "class" => named_container(KIND_CLASS, ROLE_ITEM, node),
            "module" => named_container(KIND_MOD, ROLE_ITEM, node),
            "method" | "singleton_method" => named_container(KIND_FN, ROLE_METHOD, node),
            "method_parameters" | "block_parameters" => {
                let mut names = vec![];
                syntax::parameter_list_names(node, &mut names);
                Some(Definition::Binding(Binding::Names {
                    kind: KIND_VAR,
                    role: ROLE_PARAM,
                    names,
                    scope_is_node: false,
                }))
            }
            "assignment" => {
                let name = node.child_by_field_name("left")?;
                match name.kind() {
                    "constant" => Some(binding(KIND_CONST, ROLE_ITEM, name)),
                    "instance_variable" => {
                        let parent = scope.enclosing(KIND_CLASS)?;
                        let text = syntax::node_text(name, scope.src)?;
                        let bound = scope.symbols.iter().any(|s| {
                            s.parent == parent
                                && s.kind == crate::model::KIND_FIELD
                                && scope.strings[idx(s.name)] == text
                        });
                        (!bound).then_some(Definition::Binding(Binding::Field { name, parent }))
                    }
                    "identifier" => {
                        let text = syntax::node_text(name, scope.src)?;
                        let bound = scope.symbols.iter().any(|s| {
                            s.parent == scope.container
                                && s.kind == KIND_VAR
                                && scope.strings[idx(s.name)] == text
                        });
                        (!bound).then(|| binding(KIND_VAR, ROLE_LOCAL, name))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}
