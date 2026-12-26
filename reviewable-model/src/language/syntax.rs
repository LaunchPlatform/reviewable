//! Tree-sitter helpers shared by language modules.
//!
//! These walk a node a language has already chosen. They do not decide which
//! language a file is, and they do not branch on a language name.

use tree_sitter::Node;

pub(crate) fn node_text<'a>(node: Node<'_>, src: &'a str) -> Option<&'a str> {
    node.utf8_text(src.as_bytes()).ok()
}

pub(crate) fn end_byte(node: Node<'_>) -> u32 {
    u32::try_from(node.end_byte()).unwrap_or(u32::MAX)
}

/// The name itself is a definition. The language chooses where uses begin,
/// so a collection expression can still refer to an outer binding.
pub(crate) fn loop_bindings<'a>(
    names: impl IntoIterator<Item = Node<'a>>,
    first_visible: Node<'_>,
    statement: Node<'_>,
) -> Option<super::Definition<'a>> {
    let names: Vec<_> = names
        .into_iter()
        .map(|name| (name, end_byte(name)))
        .collect();
    let start = u32::try_from(first_visible.start_byte()).ok()?;
    (!names.is_empty()).then_some(super::Definition::Binding(super::Binding::Pattern {
        names,
        scope: start..end_byte(statement),
    }))
}

pub(crate) fn is_ident(kind: &str) -> bool {
    matches!(
        kind,
        "identifier"
            | "field_identifier"
            | "property_identifier"
            | "type_identifier"
            | "shorthand_field_identifier"
            | "shorthand_property_identifier"
            | "shorthand_property_identifier_pattern"
    )
}

pub(crate) fn is_block(kind: &str) -> bool {
    matches!(
        kind,
        "block"
            | "statement_block"
            | "compound_statement"
            | "declaration_list"
            | "field_declaration_list"
    )
}

pub(crate) fn is_call_node(kind: &str) -> bool {
    matches!(
        kind,
        "call_expression" | "call" | "method_invocation" | "macro_invocation"
    )
}

pub(crate) fn is_path_node(kind: &str) -> bool {
    matches!(
        kind,
        "scoped_identifier"
            | "field_expression"
            | "attribute"
            | "member_expression"
            | "selector_expression"
            | "navigation_expression"
            | "navigation_suffix"
            | "qualified_identifier"
    )
}

pub(crate) fn is_import_node(kind: &str) -> bool {
    matches!(
        kind,
        "use_declaration"
            | "use_as_clause"
            | "import_statement"
            | "import_from_statement"
            | "import_spec"
            | "import_declaration"
    )
}

pub(crate) fn is_write_node(kind: &str) -> bool {
    matches!(
        kind,
        "assignment_expression"
            | "augmented_assignment_expression"
            | "compound_assignment_expr"
            | "assignment"
            | "augmented_assignment"
            | "assign_expression"
    )
}

pub(crate) fn is_fn_value(kind: &str) -> bool {
    matches!(
        kind,
        "arrow_function"
            | "function"
            | "function_expression"
            | "generator_function"
            | "func_literal"
            | "closure_expression"
            | "lambda"
            | "lambda_expression"
    )
}

pub(crate) fn keyword_is(node: Node<'_>, src: &str, keyword: &str) -> bool {
    let count = node.child_count();
    for index in 0..count {
        if let Some(child) = node.child(index)
            && !child.is_named()
            && node_text(child, src) == Some(keyword)
        {
            return true;
        }
    }
    false
}

pub(crate) fn collapse(text: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(ch);
    }
    if out.is_empty() { "_".to_owned() } else { out }
}

pub(crate) fn named_child(parent: Node<'_>, field: &str, node: Node<'_>) -> bool {
    parent.child_by_field_name(field) == Some(node)
}

pub(crate) fn is_call_target(expr: Node<'_>) -> bool {
    let Some(parent) = expr.parent() else {
        return false;
    };
    let function = parent.child_by_field_name("function");
    matches!(
        parent.kind(),
        "call_expression" | "call" | "generic_function"
    ) && function == Some(expr)
}

/// `obj.name(` is a method use when `name` is the field of `parent_kind`.
/// Any other occurrence of that identifier kind is a field use.
pub(crate) fn dotted_name_use(node: Node<'_>, parent_kind: &str, field: &str) -> super::NameUse {
    match node.parent() {
        Some(parent)
            if parent.kind() == parent_kind
                && named_child(parent, field, node)
                && is_call_target(parent) =>
        {
            super::NameUse::Method
        }
        _ => super::NameUse::Field,
    }
}

pub(crate) fn is_assign_target_skip(kind: &str) -> bool {
    matches!(
        kind,
        "attribute"
            | "subscript"
            | "member_expression"
            | "field_expression"
            | "selector_expression"
    )
}

pub(crate) fn collect_idents<'a>(node: Node<'a>, out: &mut Vec<Node<'a>>, depth: usize) {
    if depth > 16 {
        return;
    }
    match node.kind() {
        "identifier"
        | "field_identifier"
        | "shorthand_field_identifier"
        | "shorthand_property_identifier"
        | "shorthand_property_identifier_pattern" => out.push(node),
        // `Nav { field: local }` binds `local`. The field name is a read of
        // the field, not another binding. A shorthand `Nav { field }` keeps
        // the one token as the binding.
        "field_pattern" => {
            if let Some(pattern) = node.child_by_field_name("pattern") {
                collect_idents(pattern, out, depth + 1);
            } else if let Some(name) = node.child_by_field_name("name") {
                collect_idents(name, out, depth + 1);
            }
        }
        "type_identifier"
        | "primitive_type"
        | "scoped_type_identifier"
        | "generic_type"
        | "reference_type"
        | "pointer_type"
        | "array_type"
        | "tuple_type"
        | "function_type"
        | "type_arguments"
        | "type_parameters"
        | "type_annotation"
        | "predefined_type"
        | "type"
        | "sized_type_specifier"
        | "attribute"
        | "subscript"
        | "member_expression"
        | "field_expression"
        | "selector_expression" => {}
        _ => {
            let count = node.named_child_count();
            for index in 0..count {
                if let Some(child) = node.named_child(u32::try_from(index).unwrap_or(0)) {
                    collect_idents(child, out, depth + 1);
                }
            }
        }
    }
}

pub(crate) fn first_ident(node: Node<'_>) -> Option<Node<'_>> {
    let mut names = Vec::new();
    collect_idents(node, &mut names, 0);
    names.into_iter().next()
}

pub(crate) fn first_type_ident(node: Node<'_>) -> Option<Node<'_>> {
    if matches!(node.kind(), "type_identifier" | "identifier") {
        return Some(node);
    }
    let count = node.named_child_count();
    for index in 0..count.min(8) {
        if let Some(child) = node.named_child(u32::try_from(index).unwrap_or(0))
            && let Some(found) = first_type_ident(child)
        {
            return Some(found);
        }
    }
    None
}

pub(crate) fn ident_under(node: Node<'_>) -> Option<Node<'_>> {
    match node.kind() {
        "identifier" => Some(node),
        "pointer_declarator" | "parenthesized_declarator" | "attributed_declarator" => {
            ident_under(node.child_by_field_name("declarator")?)
        }
        _ => None,
    }
}

pub(crate) fn declarator_names<'a>(node: Node<'a>, out: &mut Vec<Node<'a>>) {
    match node.kind() {
        "identifier" | "field_identifier" => out.push(node),
        "init_declarator"
        | "attributed_declarator"
        | "parenthesized_declarator"
        | "pointer_declarator"
        | "array_declarator"
        | "function_declarator" => {
            if let Some(inner) = node.child_by_field_name("declarator") {
                declarator_names(inner, out);
            }
        }
        _ => collect_idents(node, out, 0),
    }
}

pub(crate) fn parameter_list_names<'a>(node: Node<'a>, out: &mut Vec<Node<'a>>) {
    let count = node.named_child_count();
    for index in 0..count {
        let Some(child) = node.named_child(u32::try_from(index).unwrap_or(0)) else {
            continue;
        };
        if is_ident(child.kind()) {
            out.push(child);
            continue;
        }
        if let Some(name) = child
            .child_by_field_name("name")
            .or_else(|| child.child_by_field_name("pattern"))
        {
            collect_idents(name, out, 0);
        } else if let Some(name) = first_ident(child) {
            out.push(name);
        }
    }
}

pub(crate) fn pattern_names<'a>(node: Node<'a>, out: &mut Vec<Node<'a>>) {
    if let Some(pattern) = node
        .child_by_field_name("pattern")
        .or_else(|| node.child_by_field_name("left"))
        .or_else(|| node.child_by_field_name("name"))
        && !is_assign_target_skip(pattern.kind())
    {
        collect_idents(pattern, out, 0);
    }
}

/// Locate the identifier for an archived name byte in the extraction tree.
pub(super) fn node_at(root: Node<'_>, byte: u32) -> Option<Node<'_>> {
    let start = crate::model::idx(byte);
    root.named_descendant_for_byte_range(start, start + 1)
}

/// Look up a simple receiver binding without the whole-file fallback.
pub(super) fn receiver_binding(
    file: &crate::model::PackedFile,
    name: u32,
    byte: u32,
) -> Option<u32> {
    crate::model::resolve_kept(file, name, byte, |sym| {
        sym.kind == crate::model::KIND_VAR && sym.scope_start <= byte && byte < sym.scope_end
    })
    .unique()
}
