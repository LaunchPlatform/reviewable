//! Swift definitions.
//!
//! `class`, `struct`, `enum`, `actor`, and `extension` share `class_declaration`.
//! A method written in an extension parents to the extended type when that type
//! is declared in the same file. The callee of a call is the child before
//! `call_suffix`, because this grammar does not give the call a `function` field.

use tree_sitter::Node;

use super::Binding;
use super::Container;
use super::Definition;
use super::Language;
use super::NameUse;
use super::Parent;
use super::Scope;
use super::SymbolName;
use super::syntax;
use super::unnamed_function;
use crate::model::KIND_CLASS;
use crate::model::KIND_ENUM;
use crate::model::KIND_FIELD;
use crate::model::KIND_FN;
use crate::model::KIND_IFACE;
use crate::model::KIND_IMPL;
use crate::model::KIND_STRUCT;
use crate::model::KIND_TYPE;
use crate::model::KIND_VAR;
use crate::model::ROLE_CONSTRUCTOR;
use crate::model::ROLE_ITEM;
use crate::model::ROLE_LOCAL;
use crate::model::ROLE_PARAM;

/// Tree-sitter language definition for Swift.
#[derive(Debug)]
pub struct Swift;

/// Singleton Swift language module.
pub static LANGUAGE: Swift = Swift;

impl Language for Swift {
    fn id(&self) -> &'static str {
        "swift"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["swift"]
    }

    fn grammar(&self) -> tree_sitter::Language {
        tree_sitter_swift::LANGUAGE.into()
    }

    fn highlight_query(&self) -> Option<&'static str> {
        Some(tree_sitter_swift::HIGHLIGHTS_QUERY)
    }

    fn define<'a>(&self, node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
        match node.kind() {
            "class_declaration" => type_declaration(node),
            "protocol_declaration" => named(KIND_IFACE, node),
            "typealias_declaration" => named(KIND_TYPE, node),
            "function_declaration" | "protocol_function_declaration" => function_declaration(node),
            "init_declaration" => Some(init_declaration(node)),
            "enum_entry" => named(KIND_FIELD, node),
            "lambda_literal" => Some(unnamed_function(crate::model::ROLE_CLOSURE)),
            "property_declaration" | "protocol_property_declaration" => property(node, scope),
            "parameter" | "lambda_parameter" => parameter(node),
            _ => None,
        }
    }

    fn name_use(&self, node: Node<'_>) -> Option<NameUse> {
        navigation_use(node)
    }

    fn ignored_binding(&self, name: &str) -> bool {
        name == "self"
    }

    fn is_ident(&self, kind: &str) -> bool {
        kind == "simple_identifier" || syntax::is_ident(kind)
    }

    fn is_block(&self, kind: &str) -> bool {
        matches!(
            kind,
            "statements"
                | "function_body"
                | "class_body"
                | "enum_class_body"
                | "protocol_body"
                | "computed_property"
        )
    }

    fn is_fn_value(&self, kind: &str) -> bool {
        kind == "lambda_literal" || syntax::is_fn_value(kind)
    }

    fn call_callee<'a>(&self, call: Node<'a>) -> Option<Node<'a>> {
        let mut cursor = call.walk();
        call.named_children(&mut cursor)
            .find(|child| child.kind() != "call_suffix")
    }
}

fn named(kind: u8, node: Node<'_>) -> Option<Definition<'_>> {
    let name = node.child_by_field_name("name")?;
    Some(container(kind, name, Parent::Enclosing))
}

fn type_declaration(node: Node<'_>) -> Option<Definition<'_>> {
    let name = node.child_by_field_name("name")?;
    let keyword = node.child_by_field_name("declaration_kind");
    let kind = match keyword.map(|item| item.kind()) {
        Some("struct") => KIND_STRUCT,
        Some("enum") => KIND_ENUM,
        Some("extension") => KIND_IMPL,
        _ => KIND_CLASS,
    };
    Some(container(kind, name, Parent::Enclosing))
}

fn function_declaration(node: Node<'_>) -> Option<Definition<'_>> {
    let name = node.child_by_field_name("name")?;
    Some(container(KIND_FN, name, function_parent(node)))
}

fn init_declaration(node: Node<'_>) -> Definition<'_> {
    let name = node.child_by_field_name("name").unwrap_or(node);
    container(KIND_FN, name, function_parent(node))
}

fn container<'a>(kind: u8, name: Node<'a>, parent: Parent<'a>) -> Definition<'a> {
    let role = if kind == KIND_FN && name.kind() == "init" {
        ROLE_CONSTRUCTOR
    } else if kind == KIND_FIELD {
        crate::model::ROLE_VARIANT
    } else {
        ROLE_ITEM
    };
    Definition::Container(Container {
        kind,
        role,
        name: SymbolName::Node(name),
        needs_body: false,
        allow_nobody: true,
        parent,
    })
}

fn function_parent(node: Node<'_>) -> Parent<'_> {
    extension_type(node).map_or(Parent::Enclosing, |ty| {
        Parent::Receiver(Some(type_leaf(ty)))
    })
}

/// The extended type when `node` is nested in an `extension` declaration.
fn extension_type(node: Node<'_>) -> Option<Node<'_>> {
    let mut current = node.parent();
    while let Some(parent) = current {
        if parent.kind() == "class_declaration" {
            let keyword = parent.child_by_field_name("declaration_kind")?;
            if keyword.kind() == "extension" {
                return parent.child_by_field_name("name");
            }
            return None;
        }
        current = parent.parent();
    }
    None
}

fn type_leaf(node: Node<'_>) -> Node<'_> {
    syntax::first_type_ident(node).unwrap_or(node)
}

fn property<'a>(node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
    let names = bound_names(node);
    if names.is_empty() {
        return None;
    }
    let (kind, role) = if scope.in_function() {
        (KIND_VAR, ROLE_LOCAL)
    } else {
        (KIND_FIELD, ROLE_ITEM)
    };
    Some(Definition::Binding(Binding::Names {
        kind,
        role,
        names,
        scope_is_node: false,
    }))
}

fn parameter(node: Node<'_>) -> Option<Definition<'_>> {
    let names = parameter_names(node);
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

fn bound_names(node: Node<'_>) -> Vec<Node<'_>> {
    let mut names = Vec::new();
    let mut cursor = node.walk();
    for pattern in node.children_by_field_name("name", &mut cursor) {
        if let Some(bound) = pattern.child_by_field_name("bound_identifier") {
            names.push(bound);
        }
    }
    names
}

fn parameter_names(node: Node<'_>) -> Vec<Node<'_>> {
    let mut names = Vec::new();
    let mut cursor = node.walk();
    for name in node.children_by_field_name("name", &mut cursor) {
        if name.kind() == "simple_identifier" {
            names.push(name);
        }
    }
    names
}

fn navigation_use(node: Node<'_>) -> Option<NameUse> {
    if node.kind() != "simple_identifier" {
        return None;
    }
    let suffix = node.parent()?;
    if suffix.kind() != "navigation_suffix" {
        return None;
    }
    let navigation = suffix.parent()?;
    if navigation.kind() != "navigation_expression"
        || navigation.child_by_field_name("suffix") != Some(suffix)
    {
        return None;
    }
    let method = navigation.parent().is_some_and(|parent| {
        parent.kind() == "call_expression" && call_child(parent) == Some(navigation)
    });
    Some(if method {
        NameUse::Method
    } else {
        NameUse::Field
    })
}

fn call_child(call: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = call.walk();
    call.named_children(&mut cursor)
        .find(|child| child.kind() != "call_suffix")
}

#[cfg(test)]
mod tests {
    use tree_sitter::Parser;

    use super::LANGUAGE;
    use crate::extract::extract_with;
    use crate::language::Language;
    use crate::model::KIND_FN;
    use crate::model::REF_CALL;
    use crate::model::ResolvedId;
    use crate::model::address;
    use crate::model::idx;
    use crate::model::resolve_kept;

    fn addresses_named(file: &crate::model::PackedFile, name: &str) -> Vec<String> {
        file.symbols
            .iter()
            .enumerate()
            .filter(|(_, symbol)| file.strings[idx(symbol.name)] == name)
            .map(|(index, _)| address(file, u32::try_from(index).unwrap_or(crate::model::NONE)))
            .collect()
    }

    fn file_of(src: &str) -> crate::model::PackedFile {
        let mut parser = Parser::new();
        parser
            .set_language(&LANGUAGE.grammar())
            .expect("swift grammar");
        extract_with(&mut parser, &LANGUAGE, src)
            .expect("extract")
            .file
    }

    #[test]
    fn overloads_extensions_and_calls_stay_distinct() {
        let file = file_of(
            "\
struct Box {
    var title: Int
    func read() {}
    func run() { read() }
}
func ping() {}
func ping(x: Int) {}
extension Box {
    func extra() {}
}
",
        );
        let pings = addresses_named(&file, "ping");
        assert_eq!(pings.len(), 2, "{pings:?}");
        assert_ne!(pings[0], pings[1]);
        let extra = addresses_named(&file, "extra");
        assert_eq!(extra.len(), 1, "{extra:?}");
        assert!(
            extra[0].contains("struct:Box@"),
            "extension method parents to the type, {extra:?}"
        );
        let titles = file
            .symbols
            .iter()
            .filter(|symbol| file.strings[idx(symbol.name)] == "title")
            .collect::<Vec<_>>();
        assert_eq!(titles.len(), 1, "{titles:?}");
        assert_eq!(titles[0].kind, crate::model::KIND_FIELD);
        let call = file
            .sites
            .iter()
            .find(|site| site.ref_kind == REF_CALL && file.strings[idx(site.name)] == "read")
            .expect("read call");
        let resolved = resolve_kept(&file, call.name, call.start, |symbol| {
            symbol.kind == KIND_FN
        });
        let ResolvedId::Unique(id) = resolved else {
            panic!("read() should resolve to the method, {resolved:?}");
        };
        let target = address(&file, id);
        assert!(
            target.contains("struct:Box@") && target.contains("fn:read@"),
            "{target}"
        );
    }
}
