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
use crate::model::ROLE_VARIANT;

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
            "enum_entry" => enum_cases(node),
            "guard_statement" => guard_bindings(node),
            "for_statement" => {
                let item = node.child_by_field_name("item")?;
                let name = item.named_child(0)?;
                if item.child_count() != 1 || name.kind() != "simple_identifier" {
                    return None;
                }
                let mut cursor = node.walk();
                let start = node
                    .children(&mut cursor)
                    .find(|child| matches!(child.kind(), "where_clause" | "{"))?;
                syntax::loop_bindings([name], start, node)
            }
            "lambda_literal" => Some(unnamed_function(crate::model::ROLE_CLOSURE)),
            "property_declaration" | "protocol_property_declaration" => property(node, scope),
            "parameter" | "lambda_parameter" => parameter(node),
            _ => None,
        }
    }

    fn name_use(&self, node: Node<'_>) -> Option<NameUse> {
        if node.parent()?.kind() == "value_argument_label" {
            return Some(NameUse::Label);
        }
        navigation_use(node)
    }

    fn is_assignment_target(&self, node: Node<'_>) -> bool {
        // In a.b.c only the last suffix is directly assignable.
        let Some(parent) = node.parent() else {
            return false;
        };
        let target = if parent.kind() == "navigation_suffix" {
            parent.parent().and_then(|nav| nav.parent())
        } else {
            Some(parent)
        };
        target.is_some_and(|target| {
            target.kind() == "directly_assignable_expression"
                && target.parent().is_some_and(|assignment| {
                    assignment.kind() == "assignment"
                        && syntax::named_child(assignment, "target", target)
                })
        })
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

/// Swift flattens each guard condition into children of the statement.
/// Only commas *between* conditions have no field, unlike commas inside
/// tuple patterns. Each binding is visible to the following conditions.
fn guard_bindings(node: Node<'_>) -> Option<Definition<'_>> {
    let mut pending = Vec::new();
    let mut names = Vec::new();
    let mut binding = false;
    let mut cursor = node.walk();
    if !cursor.goto_first_child() {
        return None;
    }
    loop {
        let child = cursor.node();
        match (cursor.field_name(), child.kind()) {
            (Some("bound_identifier"), "simple_identifier") => pending.push(child),
            (Some("condition"), "value_binding_pattern") => binding = true,
            (Some("condition"), "pattern") if binding && child.named_child_count() == 1 => {
                if let Some(leaf) = child
                    .named_child(0)
                    .filter(|leaf| leaf.kind() == "simple_identifier")
                {
                    pending.push(leaf);
                }
            }
            (None, "," | "else") => {
                let at = u32::try_from(child.start_byte()).ok()?;
                names.extend(pending.drain(..).map(|name| (name, at)));
                binding = false;
                if child.kind() == "else" {
                    return (!names.is_empty()).then_some(Definition::Binding(Binding::Guard {
                        names,
                        failure: at..syntax::end_byte(node),
                    }));
                }
            }
            _ => {}
        }
        if !cursor.goto_next_sibling() {
            return None;
        }
    }
}

fn named(kind: u8, node: Node<'_>) -> Option<Definition<'_>> {
    let name = node.child_by_field_name("name")?;
    Some(container(kind, name, Parent::Enclosing))
}

fn type_declaration(node: Node<'_>) -> Option<Definition<'_>> {
    let name = type_leaf(node.child_by_field_name("name")?);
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
        ROLE_VARIANT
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
        match parent.kind() {
            "function_declaration"
            | "protocol_function_declaration"
            | "init_declaration"
            | "lambda_literal" => return None,
            "class_declaration" => {
                let keyword = parent.child_by_field_name("declaration_kind")?;
                if keyword.kind() == "extension" {
                    return parent.child_by_field_name("name");
                }
                return None;
            }
            _ => current = parent.parent(),
        }
    }
    None
}

/// The last type name in a path, skipping generic arguments.
///
/// `extension Outer.Inner` parents to `Inner`. `extension Box<T>` stays `Box`.
fn type_leaf(node: Node<'_>) -> Node<'_> {
    if matches!(node.kind(), "type_identifier" | "simple_identifier") {
        return node;
    }
    let mut found = None;
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if child.kind() == "type_arguments" {
            continue;
        }
        if matches!(child.kind(), "type_identifier" | "simple_identifier") {
            found = Some(child);
        } else if child.kind() == "user_type" {
            found = Some(type_leaf(child));
        }
    }
    found.unwrap_or(node)
}

fn enum_cases(node: Node<'_>) -> Option<Definition<'_>> {
    let mut names = Vec::new();
    let mut cursor = node.walk();
    for name in node.children_by_field_name("name", &mut cursor) {
        if name.kind() == "simple_identifier" {
            names.push(name);
        }
    }
    if names.is_empty() {
        None
    } else {
        Some(Definition::Binding(Binding::Names {
            kind: KIND_FIELD,
            role: ROLE_VARIANT,
            names,
            scope_is_node: false,
        }))
    }
}

fn property<'a>(node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
    let names = bound_names(node);
    if names.is_empty() {
        return None;
    }
    let (kind, role) = if scope.in_function() || in_accessor(node) {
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

fn in_accessor(node: Node<'_>) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        if matches!(
            parent.kind(),
            "computed_property" | "willset_clause" | "didset_clause" | "willset_didset_block"
        ) {
            return true;
        }
        current = parent.parent();
    }
    false
}

fn bound_names(node: Node<'_>) -> Vec<Node<'_>> {
    let mut names = Vec::new();
    let mut cursor = node.walk();
    for pattern in node.children_by_field_name("name", &mut cursor) {
        collect_bound(pattern, &mut names);
    }
    names
}

fn collect_bound<'a>(node: Node<'a>, names: &mut Vec<Node<'a>>) {
    if node.kind() == "simple_identifier" {
        names.push(node);
        return;
    }
    let mut seen = Vec::new();
    let mut cursor = node.walk();
    for bound in node.children_by_field_name("bound_identifier", &mut cursor) {
        names.push(bound);
        seen.push(bound);
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if seen.contains(&child) {
            continue;
        }
        if matches!(
            child.kind(),
            "type_annotation" | "user_type" | "type_identifier"
        ) {
            continue;
        }
        collect_bound(child, names);
    }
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
    use crate::model::KIND_FIELD;
    use crate::model::KIND_FN;
    use crate::model::KIND_VAR;
    use crate::model::REF_CALL;
    use crate::model::ROLE_LOCAL;
    use crate::model::ROLE_METHOD;
    use crate::model::ROLE_NESTED;
    use crate::model::ROLE_VARIANT;
    use crate::model::ResolvedId;
    use crate::model::address;
    use crate::model::idx;
    use crate::model::publish;
    use crate::model::resolve_call_site;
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
        publish(
            extract_with(&mut parser, &LANGUAGE, src)
                .expect("extract")
                .file,
        )
    }

    fn call_at(file: &crate::model::PackedFile, src: &str, name: &str, snippet: &str) -> usize {
        let start = src
            .find(snippet)
            .unwrap_or_else(|| panic!("snippet not found: {snippet}"));
        let start = u32::try_from(start).unwrap_or(crate::model::NONE);
        file.sites
            .iter()
            .position(|site| {
                site.ref_kind == REF_CALL
                    && file.strings[idx(site.name)] == name
                    && site.start >= start
            })
            .unwrap_or_else(|| panic!("call {name} after {snippet}"))
    }

    fn symbol_named<'a>(
        file: &'a crate::model::PackedFile,
        name: &str,
    ) -> Vec<&'a crate::model::PackedSym> {
        file.symbols
            .iter()
            .filter(|symbol| file.strings[idx(symbol.name)] == name)
            .collect()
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

    #[test]
    fn a_struct_method_is_not_a_free_function() {
        let src = "\
struct Box {
    func read() {}
    func run() { self.read(); super.read() }
}
func outside() { read() }
";
        let file = file_of(src);
        let read = symbol_named(&file, "read");
        assert_eq!(read.len(), 1, "{read:?}");
        assert_eq!(read[0].role, ROLE_METHOD);
        let ResolvedId::Unique(id) =
            resolve_call_site(&file, call_at(&file, src, "read", "self.read()"))
        else {
            panic!("self.read() should bind to the method");
        };
        assert!(address(&file, id).contains("fn:read@"));
        let ResolvedId::Unique(super_id) =
            resolve_call_site(&file, call_at(&file, src, "read", "super.read()"))
        else {
            panic!("super.read() should bind to the method");
        };
        assert!(address(&file, super_id).contains("fn:read@"));
        let resolved = resolve_call_site(&file, call_at(&file, src, "read", "func outside"));
        assert!(
            matches!(resolved, ResolvedId::Candidates(ref ids) if ids.is_empty()),
            "a free call must not jump to Box.read, {resolved:?}"
        );
    }

    #[test]
    fn extension_of_a_nested_type_parents_to_the_inner_name() {
        let file = file_of(
            "\
struct Outer {
    struct Inner {}
}
extension Outer.Inner {
    func extra() {}
}
",
        );
        let extra = symbol_named(&file, "extra");
        assert_eq!(extra.len(), 1, "{extra:?}");
        let parent = file.symbols[idx(extra[0].parent)];
        assert_eq!(file.strings[idx(parent.name)], "Inner");
        assert_eq!(parent.kind, crate::model::KIND_STRUCT);
        let extensions = file
            .symbols
            .iter()
            .filter(|symbol| symbol.kind == crate::model::KIND_IMPL)
            .map(|symbol| file.strings[idx(symbol.name)].as_str())
            .collect::<Vec<_>>();
        assert_eq!(extensions, ["Inner"]);
    }

    #[test]
    fn a_nested_function_stays_inside_its_method() {
        let src = "\
struct Box {}
extension Box {
    func extra() { func nested() {} }
    func other() { nested() }
}
";
        let file = file_of(src);
        let nested = symbol_named(&file, "nested");
        assert_eq!(nested.len(), 1, "{nested:?}");
        let parent_id = nested[0].parent;
        let parent = file.symbols[idx(parent_id)];
        assert_eq!(file.strings[idx(parent.name)], "extra");
        assert_eq!(nested[0].role, ROLE_NESTED);
    }

    #[test]
    fn one_case_line_keeps_every_name() {
        let file = file_of("enum Color { case red, green, blue }\n");
        for name in ["red", "green", "blue"] {
            let cases = symbol_named(&file, name);
            assert_eq!(cases.len(), 1, "{name}: {cases:?}");
            assert_eq!(cases[0].kind, KIND_FIELD);
            assert_eq!(cases[0].role, ROLE_VARIANT);
        }
    }

    #[test]
    fn a_getter_local_and_a_tuple_binding_stay_locals() {
        let file = file_of(
            "\
struct Box {
    var title: Int {
        let local = 1
        return local
    }
}
func pair() {
    let (left, right) = (1, 2)
}
",
        );
        let local = symbol_named(&file, "local");
        assert_eq!(local.len(), 1, "{local:?}");
        assert_eq!(local[0].kind, KIND_VAR);
        assert_eq!(local[0].role, ROLE_LOCAL);
        assert_eq!(symbol_named(&file, "title").len(), 1);
        assert_eq!(symbol_named(&file, "title")[0].kind, KIND_FIELD);
        assert_eq!(symbol_named(&file, "left").len(), 1);
        assert_eq!(symbol_named(&file, "right").len(), 1);
        assert_eq!(symbol_named(&file, "left")[0].kind, KIND_VAR);
    }
}
