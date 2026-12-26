//! C++ reuses C bindings except where declarators and class members differ.
use tree_sitter::Node;

use super::{
    Container, Definition, Language, NameUse, Parent, Scope, SymbolName, binding, c,
    named_container, syntax,
};
use crate::model::{KIND_CLASS, KIND_FIELD, KIND_FN, KIND_MOD, KIND_TYPE, ROLE_ITEM, ROLE_METHOD};

pub(super) struct Cpp;
pub(super) static LANGUAGE: Cpp = Cpp;

impl Language for Cpp {
    fn id(&self) -> &'static str {
        "cpp"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["cpp", "cc", "cxx", "hpp", "hh", "hxx", "ipp"]
    }
    fn grammar(&self) -> tree_sitter::Language {
        tree_sitter_cpp::LANGUAGE.into()
    }
    fn highlight_query(&self) -> Option<&'static str> {
        Some(tree_sitter_c::HIGHLIGHT_QUERY)
    }
    fn extra_highlight_queries(&self) -> &'static [&'static str] {
        &[tree_sitter_cpp::HIGHLIGHT_QUERY]
    }

    fn recover_definitions(&self, error: Node<'_>) -> bool {
        // Preprocessor branches can prevent the parser closing an entire
        // outer namespace even when the inner definitions are intact.
        error
            .parent()
            .is_some_and(|p| p.kind() == "translation_unit")
            && error.child(0).is_some_and(|n| n.kind() == "namespace")
    }

    fn is_ident(&self, kind: &str) -> bool {
        syntax::is_ident(kind) || kind == "namespace_identifier"
    }

    fn name_use(&self, node: Node<'_>) -> Option<NameUse> {
        c::LANGUAGE.name_use(node)
    }

    fn define<'a>(&self, node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
        match node.kind() {
            "for_range_loop" => {
                let mut names = Vec::new();
                syntax::declarator_names(node.child_by_field_name("declarator")?, &mut names);
                let body = node.child_by_field_name("body")?;
                syntax::loop_bindings(names, body, body)
            }
            "class_specifier" => {
                node.child_by_field_name("body")?;
                named_container(KIND_CLASS, ROLE_ITEM, node)
            }
            "namespace_definition" => named_container(KIND_MOD, ROLE_ITEM, node),
            "alias_declaration" => named_container(KIND_TYPE, ROLE_ITEM, node),
            "field_declaration" | "function_definition" | "declaration" => {
                let decl = node.child_by_field_name("declarator")?;
                if let Some(function) = function(decl, scope) {
                    return Some(function);
                }
                if node.kind() == "field_declaration" {
                    let mut names = Vec::new();
                    syntax::declarator_names(decl, &mut names);
                    return Some(binding(KIND_FIELD, ROLE_ITEM, *names.first()?));
                }
                c::LANGUAGE.define(node, scope)
            }
            _ => c::LANGUAGE.define(node, scope),
        }
    }
}

fn function<'a>(mut decl: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
    // Return pointers and references wrap a function declarator. A pointer
    // inside the name instead declares a variable holding a function pointer.
    while matches!(decl.kind(), "pointer_declarator" | "reference_declarator") {
        decl = decl
            .child_by_field_name("declarator")
            .or_else(|| decl.named_child(0))?;
    }
    if decl.kind() != "function_declarator" {
        return None;
    }
    let name = decl.child_by_field_name("declarator")?;
    let (name, parent) = match name.kind() {
        "qualified_identifier" => (
            name.child_by_field_name("name")?,
            Parent::Receiver(name.child_by_field_name("scope")),
        ),
        "identifier" | "field_identifier" => (name, Parent::Enclosing),
        _ => return None,
    };
    let method = matches!(&parent, Parent::Receiver(_))
        || matches!(
            scope.container_kind,
            Some(KIND_CLASS | crate::model::KIND_STRUCT)
        );
    Some(Definition::Container(Container {
        kind: KIND_FN,
        role: if method { ROLE_METHOD } else { ROLE_ITEM },
        name: SymbolName::Node(name),
        needs_body: false,
        allow_nobody: true,
        parent,
    }))
}
