//! Rust definitions: items, impl labels, modules, and field calls.

use tree_sitter::Node;

use super::Container;
use super::Definition;
use super::Language;
use super::NameUse;
use super::Parent;
use super::Scope;
use super::SymbolName;
use super::named_container;
use super::syntax;
use super::unnamed_function;
use crate::model::KIND_CONST;
use crate::model::KIND_ENUM;
use crate::model::KIND_FIELD;
use crate::model::KIND_FN;
use crate::model::KIND_IMPL;
use crate::model::KIND_MACRO;
use crate::model::KIND_MOD;
use crate::model::KIND_STRUCT;
use crate::model::KIND_TRAIT;
use crate::model::KIND_TYPE;
use crate::model::KIND_UNION;
use crate::model::KIND_VAR;
use crate::model::ROLE_ITEM;
use crate::model::ROLE_LOCAL;
use crate::model::ROLE_PARAM;
use crate::model::ROLE_VARIANT;

/// Tree-sitter language definition for Rust.
#[derive(Debug)]
pub struct Rust;

/// Singleton Rust language module.
pub static LANGUAGE: Rust = Rust;

// A named formatting argument is not an assignment to a local. Blank its
// label without moving the expression or touching assignments inside blocks.
fn mask_format_labels(node: Node<'_>, source: &mut String) {
    let mut cursor = node.walk();
    let mut start_arg = true;
    let mut label = None;
    for token in node
        .children(&mut cursor)
        .skip(1)
        .filter(|child| !child.is_extra())
    {
        if token.kind() == "="
            && let Some(start) = label
        {
            let end = token.end_byte() - node.start_byte();
            source.replace_range(start..end, &" ".repeat(end - start));
        }
        label = (start_arg && token.kind() == "identifier")
            .then_some(token.start_byte() - node.start_byte());
        start_arg = token.kind() == ",";
    }
}

impl Language for Rust {
    fn id(&self) -> &'static str {
        "rust"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["rs"]
    }

    fn grammar(&self) -> tree_sitter::Language {
        tree_sitter_rust::LANGUAGE.into()
    }

    fn highlight_query(&self) -> Option<&'static str> {
        Some(tree_sitter_rust::HIGHLIGHTS_QUERY)
    }

    fn extra_highlight_queries(&self) -> &'static [&'static str] {
        // The upstream query groups boolean literals with constants. Give
        // them the same boolean capture as other grammars so partial patch hunks
        // can distinguish literals from names before indexing finishes.
        &["(boolean_literal) @boolean"]
    }

    fn define<'a>(&self, node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
        match node.kind() {
            "function_item" | "function_signature_item" => {
                named_container(KIND_FN, ROLE_ITEM, node)
            }
            "struct_item" => named_container(KIND_STRUCT, ROLE_ITEM, node),
            "enum_item" => named_container(KIND_ENUM, ROLE_ITEM, node),
            "union_item" => named_container(KIND_UNION, ROLE_ITEM, node),
            "trait_item" => named_container(KIND_TRAIT, ROLE_ITEM, node),
            "impl_item" => Some(impl_item(node, scope.src)),
            "type_item" => named_container(KIND_TYPE, ROLE_ITEM, node),
            "mod_item" => named_container(KIND_MOD, ROLE_ITEM, node),
            "enum_variant" => named_container(KIND_FIELD, ROLE_VARIANT, node),
            "field_declaration" => named_container(KIND_FIELD, ROLE_ITEM, node),
            "const_item" | "static_item" => named_container(KIND_CONST, ROLE_ITEM, node),
            "macro_definition" => named_container(KIND_MACRO, ROLE_ITEM, node),
            "closure_expression" => Some(unnamed_function(crate::model::ROLE_CLOSURE)),
            "closure_parameters" => closure_parameters(node),
            "match_arm" | "last_match_arm" => match_bindings(node, scope.src),
            "let_condition" => conditional_bindings(node, scope.src),
            "let_declaration" | "parameter" | "for_expression" => binding(node, scope),
            _ => None,
        }
    }

    fn function_docs<'a>(&self, function: Node<'a>) -> Vec<Node<'a>> {
        let mut docs = Vec::new();
        let mut previous = function.prev_named_sibling();
        while let Some(node) = previous {
            match node.kind() {
                "attribute_item" => {}
                "line_comment" | "block_comment" => {
                    if node.child_by_field_name("inner").is_some() {
                        break;
                    }
                    if node.child_by_field_name("outer").is_some() {
                        docs.push(node);
                    }
                }
                _ => break,
            }
            previous = node.prev_named_sibling();
        }
        if let Some(body) = function.child_by_field_name("body") {
            let mut cursor = body.walk();
            for child in body.named_children(&mut cursor) {
                if !matches!(
                    child.kind(),
                    "line_comment" | "block_comment" | "inner_attribute_item"
                ) {
                    break;
                }
                if child.child_by_field_name("inner").is_some() {
                    docs.push(child);
                }
            }
        }
        docs
    }

    fn macro_expressions(&self, node: Node<'_>, src: &str) -> Option<(String, u32)> {
        let invocation = node.parent()?;
        if invocation.kind() != "macro_invocation" {
            return None;
        }
        let path = invocation.child_by_field_name("macro")?;
        let name = path
            .child_by_field_name("name")
            .unwrap_or(path)
            .utf8_text(src.as_bytes())
            .ok()?;
        // Arbitrary macros can quote code or take patterns instead of expressions.
        let logging = matches!(name, "trace" | "debug" | "info" | "warn" | "error");
        if let Some(prefix) = path.child_by_field_name("path") {
            let prefix = prefix
                .utf8_text(src.as_bytes())
                .ok()?
                .trim_start_matches("::");
            let known_prefix = if logging {
                matches!(prefix, "log" | "tracing")
            } else {
                matches!(prefix, "std" | "core" | "alloc")
            };
            if !known_prefix {
                return None;
            }
        }
        match name {
            "matches" | "assert" | "assert_eq" | "assert_ne" | "debug_assert"
            | "debug_assert_eq" | "debug_assert_ne" | "dbg" | "vec" | "format" | "format_args"
            | "print" | "println" | "eprint" | "eprintln" | "write" | "writeln" | "panic"
            | "unreachable" => {}
            _ if logging => {}
            _ => return None,
        }
        // Only the scrutinee of matches! is an expression. Leave the pattern
        // on the regular token walk so Err(Failure(_)) never becomes calls.
        let mut cursor = node.walk();
        let (end, resume) = if name == "matches" {
            let (index, comma) = node
                .children(&mut cursor)
                .enumerate()
                .find(|(_, child)| child.kind() == ",")?;
            (comma.start_byte(), u32::try_from(index + 1).ok()?)
        } else {
            (node.end_byte().checked_sub(1)?, node.child_count())
        };
        let args = src.get(node.start_byte() + 1..end)?;
        if !args.contains('(') {
            return None;
        }
        // An array handles comma-separated expressions and vec![value; count].
        let mut source = format!("[{args}];");
        if !matches!(name, "matches" | "dbg" | "vec") && args.contains('=') {
            mask_format_labels(node, &mut source);
        }
        Some((source, resume))
    }

    fn name_use(&self, node: Node<'_>) -> Option<NameUse> {
        if node.kind() == "field_identifier" {
            Some(syntax::dotted_name_use(node, "field_expression", "field"))
        } else {
            None
        }
    }

    fn function_value<'a>(&self, node: Node<'a>) -> Option<Vec<Node<'a>>> {
        rust_function_value(node)
    }
}

/// A function item passed into a call, rather than written as a call.
///
/// `any(foo)`, `map(foo)`, `filter(foo)`, and a callback argument are a bare
/// name. `any(module::func)` is that path. The callee of `foo()` is not this
/// shape.
fn rust_function_value(node: Node<'_>) -> Option<Vec<Node<'_>>> {
    if node.kind() != "identifier" {
        return None;
    }
    let (expr, qualifiers) = value_expression(node)?;
    if !is_call_argument(expr) {
        return None;
    }
    Some(qualifiers)
}

fn value_expression(node: Node<'_>) -> Option<(Node<'_>, Vec<Node<'_>>)> {
    let mut expr = node;
    let mut qualifiers = Vec::new();
    if let Some(parent) = node.parent()
        && parent.kind() == "scoped_identifier"
    {
        let name = parent.child_by_field_name("name")?;
        if name != node {
            return None;
        }
        qualifiers = path_qualifiers(parent)?;
        expr = parent;
    }
    if let Some(parent) = expr.parent()
        && parent.kind() == "generic_function"
        && parent.child_by_field_name("function") == Some(expr)
    {
        expr = parent;
    }
    Some((expr, qualifiers))
}

fn path_qualifiers(scoped: Node<'_>) -> Option<Vec<Node<'_>>> {
    let mut out = Vec::new();
    let path = scoped.child_by_field_name("path")?;
    push_qualifier(path, &mut out)?;
    if out.is_empty() { None } else { Some(out) }
}

fn push_qualifier<'a>(node: Node<'a>, out: &mut Vec<Node<'a>>) -> Option<()> {
    match node.kind() {
        "identifier" | "crate" | "self" | "super" => {
            out.push(node);
            Some(())
        }
        "scoped_identifier" => {
            if let Some(path) = node.child_by_field_name("path") {
                push_qualifier(path, out)?;
            }
            let name = node.child_by_field_name("name")?;
            push_qualifier(name, out)
        }
        _ => None,
    }
}

fn is_call_argument(expr: Node<'_>) -> bool {
    let Some(parent) = expr.parent() else {
        return false;
    };
    if parent.kind() != "arguments" {
        return false;
    }
    let Some(call) = parent.parent() else {
        return false;
    };
    call.kind() == "call_expression" && call.child_by_field_name("arguments") == Some(parent)
}

fn impl_item<'a>(node: Node<'a>, src: &str) -> Definition<'a> {
    let at = node
        .child_by_field_name("type")
        .and_then(syntax::first_type_ident)
        .unwrap_or(node);
    let ty = node
        .child_by_field_name("type")
        .and_then(|child| syntax::node_text(child, src))
        .unwrap_or("_");
    let tr = node
        .child_by_field_name("trait")
        .and_then(|child| syntax::node_text(child, src));
    let label = match tr {
        Some(tr) => format!("{} for {}", syntax::collapse(tr), syntax::collapse(ty)),
        None => syntax::collapse(ty),
    };
    let text = if label.chars().count() > 120 {
        label.chars().take(120).collect()
    } else {
        label
    };
    Definition::Container(Container {
        kind: KIND_IMPL,
        role: ROLE_ITEM,
        name: SymbolName::Label { text, at },
        needs_body: false,
        allow_nobody: true,
        parent: Parent::Enclosing,
    })
}

/// `|ui|` is a pattern, not a `parameter` node. Without its own binding every
/// `ui` inside the closure is recorded as a use of the name already in scope.
fn closure_parameters(node: Node<'_>) -> Option<Definition<'_>> {
    let mut names = Vec::new();
    let count = node.named_child_count();
    for index in 0..count {
        let Some(child) = node.named_child(u32::try_from(index).unwrap_or(0)) else {
            continue;
        };
        if child.kind() == "parameter" {
            continue;
        }
        collect_pattern_names(child, None, &mut names, 0);
    }
    if names.is_empty() {
        return None;
    }
    Some(Definition::Binding(super::Binding::Names {
        kind: KIND_VAR,
        role: ROLE_PARAM,
        names,
        scope_is_node: false,
    }))
}

fn binding<'a>(node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
    let pattern = node.child_by_field_name("pattern")?;
    let mut names = Vec::new();
    let refutable = node.child_by_field_name("alternative").map(|_| scope.src);
    collect_pattern_names(pattern, refutable, &mut names, 0);
    let scope = match node.kind() {
        "parameter" => {
            return Some(Definition::Binding(super::Binding::Names {
                kind: KIND_VAR,
                role: ROLE_PARAM,
                names,
                scope_is_node: false,
            }));
        }
        // The iterator expression still sees the previous binding.
        "for_expression" => {
            let body = node.child_by_field_name("body")?;
            u32::try_from(body.start_byte()).ok()?..syntax::end_byte(body)
        }
        // This also excludes a diverging let-else block.
        _ => syntax::end_byte(node)..scope.scope_end,
    };
    Some(Definition::Binding(super::Binding::Pattern {
        names: declarations(pattern, names),
        scope,
    }))
}

// Only an or-pattern can repeat a declaration. Extending a binding to the
// end of a whole tuple would also capture later paths like (name, name::ITEM).
fn declarations<'a>(pattern: Node<'a>, names: Vec<Node<'a>>) -> Vec<(Node<'a>, u32)> {
    names
        .into_iter()
        .map(|name| {
            let mut end = syntax::end_byte(name);
            let mut node = name;
            while node != pattern {
                let Some(parent) = node.parent() else { break };
                if parent.kind() == "or_pattern" {
                    end = syntax::end_byte(parent);
                }
                node = parent;
            }
            (name, end)
        })
        .collect()
}

fn conditional_bindings<'a>(node: Node<'a>, src: &str) -> Option<Definition<'a>> {
    let mut owner = node.parent()?;
    if owner.kind() == "let_chain" {
        owner = owner.parent()?;
    }
    let body = match owner.kind() {
        "if_expression" => owner.child_by_field_name("consequence")?,
        "while_expression" => owner.child_by_field_name("body")?,
        "match_pattern" => owner.parent()?.child_by_field_name("value")?,
        _ => return None,
    };
    let mut names = Vec::new();
    let pattern = node.child_by_field_name("pattern")?;
    collect_pattern_names(pattern, Some(src), &mut names, 0);
    Some(Definition::Binding(super::Binding::Pattern {
        names: declarations(pattern, names),
        scope: syntax::end_byte(node)..syntax::end_byte(body),
    }))
}

fn match_bindings<'a>(arm: Node<'a>, src: &str) -> Option<Definition<'a>> {
    let mut names = Vec::new();
    collect_pattern_names(
        arm.child_by_field_name("pattern")?,
        Some(src),
        &mut names,
        0,
    );
    Some(Definition::Binding(super::Binding::Names {
        kind: KIND_VAR,
        role: ROLE_LOCAL,
        names,
        scope_is_node: true,
    }))
}

// Only refutable patterns use the uppercase constant heuristic. An ordinary
// parameter or let binding can legitimately have an uppercase name.
fn collect_pattern_names<'a>(
    node: Node<'a>,
    refutable_src: Option<&str>,
    names: &mut Vec<Node<'a>>,
    depth: usize,
) {
    if depth > 32 {
        return;
    }
    match node.kind() {
        "shorthand_field_identifier" => names.push(node),
        "identifier" => {
            // Bare constants and unit variants like None also parse as identifiers.
            let name = refutable_src
                .and_then(|src| syntax::node_text(node, src))
                .unwrap_or_default();
            let bare = name.trim_start_matches("r#").trim_start_matches('_');
            if !bare.starts_with(char::is_uppercase) {
                names.push(node);
            }
        }
        "match_pattern"
        | "struct_pattern"
        | "tuple_struct_pattern"
        | "field_pattern"
        | "tuple_pattern"
        | "slice_pattern"
        | "captured_pattern"
        | "ref_pattern"
        | "reference_pattern"
        | "mut_pattern"
        | "or_pattern" => {
            let constructor = node.child_by_field_name("type");
            let guard = node.child_by_field_name("condition");
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if child.is_extra() || Some(child) == constructor || Some(child) == guard {
                    continue;
                }
                // mut X, ref X and X @ pattern explicitly introduce X. Only
                // the left side of @ is guaranteed to be a binding.
                let explicit = matches!(node.kind(), "ref_pattern" | "mut_pattern")
                    || (node.kind() == "captured_pattern" && node.named_child(0) == Some(child));
                let src = if explicit && child.kind() == "identifier" {
                    None
                } else {
                    refutable_src
                };
                collect_pattern_names(child, src, names, depth + 1);
                // All alternatives must bind the same names. Keep one definition.
                if node.kind() == "or_pattern" {
                    break;
                }
            }
        }
        _ => {}
    }
}
