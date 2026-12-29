//! JavaScript, TypeScript, and TSX share a syntax module.
//!
//! Top-level `const` is a const item. `const` inside a function is a variable.
//! A named function value is a function. A bare arrow is an unnamed closure,
//! and its single parameter shares that closure's first byte.

use tree_sitter::Node;

use super::Binding;
use super::Declarator;
use super::Definition;
use super::Language;
use super::NameUse;
use super::Scope;
use super::named_container;
use super::syntax;
use super::unnamed_function;
use crate::model::KIND_CLASS;
use crate::model::KIND_CONST;
use crate::model::KIND_ENUM;
use crate::model::KIND_FIELD;
use crate::model::KIND_FN;
use crate::model::KIND_IFACE;
use crate::model::KIND_MOD;
use crate::model::KIND_TYPE;
use crate::model::KIND_VAR;
use crate::model::ROLE_CLOSURE;
use crate::model::ROLE_ITEM;
use crate::model::ROLE_LOCAL;
use crate::model::ROLE_METHOD;
use crate::model::ROLE_PARAM;
use crate::model::ROLE_TYPE_PARAM;

enum Grammar {
    JavaScript,
    TypeScript,
    Tsx,
}

pub(super) struct Script {
    id: &'static str,
    extensions: &'static [&'static str],
    grammar: Grammar,
    typescript: bool,
}

pub(super) static JAVASCRIPT: Script = Script {
    id: "javascript",
    extensions: &["js", "jsx", "mjs", "cjs"],
    grammar: Grammar::JavaScript,
    typescript: false,
};

pub(super) static TYPESCRIPT: Script = Script {
    id: "typescript",
    extensions: &["ts"],
    grammar: Grammar::TypeScript,
    typescript: true,
};

pub(super) static TSX: Script = Script {
    id: "tsx",
    extensions: &["tsx"],
    grammar: Grammar::Tsx,
    typescript: true,
};

impl Language for Script {
    fn id(&self) -> &'static str {
        self.id
    }

    fn extensions(&self) -> &'static [&'static str] {
        self.extensions
    }

    fn grammar(&self) -> tree_sitter::Language {
        match self.grammar {
            Grammar::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Grammar::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Grammar::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        }
    }

    fn highlight_query(&self) -> Option<&'static str> {
        // Base JavaScript query. It compiles on the TypeScript and TSX grammars
        // and carries strings, comments, and ordinary keywords. The TypeScript
        // crate's own query is only the type and TS-keyword overlay.
        Some(tree_sitter_javascript::HIGHLIGHT_QUERY)
    }

    fn extra_highlight_queries(&self) -> &'static [&'static str] {
        // The JSX query compiles on JavaScript and TSX. The TypeScript grammar
        // has no JSX node types, so that query is omitted for `.ts`.
        match self.grammar {
            Grammar::JavaScript => {
                const QUERIES: &[&str] = &[tree_sitter_javascript::JSX_HIGHLIGHT_QUERY];
                QUERIES
            }
            Grammar::TypeScript => {
                const QUERIES: &[&str] = &[tree_sitter_typescript::HIGHLIGHTS_QUERY];
                QUERIES
            }
            Grammar::Tsx => {
                const QUERIES: &[&str] = &[
                    tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
                    tree_sitter_typescript::HIGHLIGHTS_QUERY,
                ];
                QUERIES
            }
        }
    }

    fn define<'a>(&self, node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
        match node.kind() {
            "function_declaration" | "generator_function_declaration" | "function_signature" => {
                named_container(KIND_FN, ROLE_ITEM, node)
            }
            "method_definition" | "method_signature" => named_container(KIND_FN, ROLE_METHOD, node),
            "class_declaration" | "abstract_class_declaration" => {
                named_container(KIND_CLASS, ROLE_ITEM, node)
            }
            "public_field_definition" | "property_signature" | "property_definition" => {
                named_container(KIND_FIELD, ROLE_ITEM, node)
            }
            "arrow_function" | "function_expression" | "generator_function" => {
                Some(unnamed_function(ROLE_CLOSURE))
            }
            "interface_declaration" if self.typescript => {
                named_container(KIND_IFACE, ROLE_ITEM, node)
            }
            "type_alias_declaration" if self.typescript => {
                named_container(KIND_TYPE, ROLE_ITEM, node)
            }
            "enum_declaration" if self.typescript => named_container(KIND_ENUM, ROLE_ITEM, node),
            "internal_module" | "module" | "ambient_declaration" if self.typescript => {
                named_container(KIND_MOD, ROLE_ITEM, node)
            }
            "lexical_declaration" | "variable_declaration" => declaration(node, scope),
            "for_in_statement" => {
                let kind = node.child_by_field_name("kind")?;
                let name = node.child_by_field_name("left")?;
                if !matches!(kind.kind(), "let" | "const") || name.kind() != "identifier" {
                    return None;
                }
                // The lexical binding shadows outer names even while evaluating
                // the iterable (the temporal dead zone).
                syntax::loop_bindings([name], node.child_by_field_name("right")?, node)
            }
            "type_parameter" if self.typescript => {
                // The parameter belongs to its immediate declaration. In a generic
                // method signature that is the method, not the enclosing interface.
                let owner = node.parent()?.parent()?;
                Some(Definition::Binding(Binding::Declarators {
                    kind: KIND_VAR,
                    role: ROLE_TYPE_PARAM,
                    items: vec![Declarator::Names {
                        node,
                        names: vec![node.child_by_field_name("name")?],
                        scope_end: syntax::end_byte(owner),
                    }],
                }))
            }
            "formal_parameters" => {
                let mut names = Vec::new();
                syntax::parameter_list_names(node, &mut names);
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

    fn is_implicit_call(&self, node: Node<'_>, name: &str) -> bool {
        // Only a simple component tag names a bare function. Intrinsics and
        // custom elements are strings, and dotted tags need receiver evidence.
        node.kind() == "identifier"
            && name.starts_with(char::is_uppercase)
            && !name.contains('-')
            && node.parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    "jsx_opening_element" | "jsx_self_closing_element"
                ) && syntax::named_child(parent, "name", node)
            })
    }

    fn function_value<'a>(&self, node: Node<'a>) -> Option<Vec<Node<'a>>> {
        // The shared linker checks the binding, so a shadowing local remains
        // a read. Dotted arguments need receiver evidence and are not bare names.
        (node.kind() == "identifier" && node.parent()?.kind() == "arguments").then(Vec::new)
    }

    fn refine_sites(&self, file: &mut crate::model::PackedFile, _: Node<'_>, _: &str) {
        use crate::model::{
            NONE, REF_CALL, REF_IMPLICIT_CALL, REF_READ, REF_VALUE, idx, name_hits, resolve_kept,
        };
        for i in 0..file.sites.len() {
            let site = file.sites[i];
            // A local value still supports navigation, but must not acquire a
            // same-named function from another file. Ignore type-only names.
            if site.ref_kind == REF_IMPLICIT_CALL {
                let binding = resolve_kept(file, site.name, site.start, |s| {
                    matches!(s.kind, KIND_VAR | KIND_CONST | KIND_CLASS | KIND_FN)
                        && !matches!(s.role, ROLE_METHOD | ROLE_TYPE_PARAM)
                        && (s.visible_at(file, site.start)
                            || (matches!(s.kind, KIND_CLASS | KIND_CONST) && s.parent == NONE))
                });
                if let Some(id) = binding.unique()
                    && file.symbols[idx(id)].kind != KIND_FN
                {
                    file.sites[i].ref_kind = REF_READ;
                    file.sites[i].constrain(id);
                } else {
                    file.sites[i].ref_kind = REF_CALL;
                }
                continue;
            }
            if site.ref_kind != REF_VALUE
                || !name_hits(file, site.name)
                    .iter()
                    .any(|&(_, id)| file.symbols[idx(id)].role == ROLE_METHOD)
            {
                continue;
            }
            // A bare argument cannot refer to an instance method by name.
            let target = resolve_kept(file, site.name, site.start, |s| {
                !matches!(s.role, ROLE_METHOD | ROLE_TYPE_PARAM)
            })
            .unique();
            if let Some(id) = target
                && file.symbols[idx(id)].kind != KIND_FN
            {
                file.sites[i].ref_kind = crate::model::REF_READ;
            }
            file.sites[i].constrain(target.unwrap_or(NONE));
        }
    }

    fn name_use(&self, node: Node<'_>) -> Option<NameUse> {
        if node.kind() == "type_identifier" && node.parent()?.kind() == "nested_type_identifier" {
            return Some(NameUse::QualifiedType);
        }
        if node.kind() != "property_identifier" {
            return None;
        }
        let Some(parent) = node.parent() else {
            return Some(NameUse::Field);
        };
        match parent.kind() {
            "method_definition" | "method_signature" | "abstract_method_signature" => None,
            "member_expression" | "decorator_member_expression" => {
                if !syntax::named_child(parent, "property", node) {
                    return None;
                }
                Some(if syntax::is_call_target(parent) {
                    NameUse::Method
                } else {
                    NameUse::Field
                })
            }
            _ => Some(NameUse::Field),
        }
    }

    fn sole_parameter<'a>(&self, node: Node<'a>) -> Option<Node<'a>> {
        if node.kind() != "arrow_function" {
            return None;
        }
        let param = node.child_by_field_name("parameter")?;
        if syntax::is_ident(param.kind()) {
            Some(param)
        } else {
            None
        }
    }
}

fn declaration<'a>(node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
    let (kind, role) = if node.kind() == "lexical_declaration"
        && syntax::keyword_is(node, scope.src, "const")
        && !scope.in_function()
    {
        (KIND_CONST, ROLE_ITEM)
    } else {
        (KIND_VAR, ROLE_LOCAL)
    };
    let mut items = Vec::new();
    let count = node.named_child_count();
    for index in 0..count {
        let Some(child) = node.named_child(u32::try_from(index).unwrap_or(0)) else {
            continue;
        };
        if child.kind() != "variable_declarator" {
            continue;
        }
        if function_value(child) {
            if let Some(item) = function_declarator(child) {
                items.push(item);
            }
            continue;
        }
        let mut names = Vec::new();
        if let Some(name) = child.child_by_field_name("name") {
            syntax::collect_idents(name, &mut names, 0);
        }
        if names.is_empty() {
            continue;
        }
        items.push(Declarator::Names {
            node: child,
            names,
            scope_end: scope.scope_end.max(syntax::end_byte(child)),
        });
    }
    if items.is_empty() {
        None
    } else {
        Some(Definition::Binding(Binding::Declarators {
            kind,
            role,
            items,
        }))
    }
}

fn function_value(node: Node<'_>) -> bool {
    node.child_by_field_name("value")
        .is_some_and(|value| syntax::is_fn_value(value.kind()))
}

fn function_declarator(node: Node<'_>) -> Option<Declarator<'_>> {
    let name_node = node
        .child_by_field_name("name")
        .or_else(|| node.child_by_field_name("pattern"))?;
    let leaf = if syntax::is_ident(name_node.kind()) {
        name_node
    } else {
        syntax::first_ident(name_node)?
    };
    let value = node.child_by_field_name("value")?;
    Some(Declarator::Function { name: leaf, value })
}
