//! Walk a Tree-sitter tree into the packed file model.
//!
//! The walk is structural. It is not a typechecker. Names come from the grammar's
//! name fields, and references are identifier nodes that are not those names.

use std::collections::HashMap;

use tree_sitter::Node;
use tree_sitter::Parser;

use crate::model::KIND_CLASS;
use crate::model::KIND_CONST;
use crate::model::KIND_ENUM;
use crate::model::KIND_FIELD;
use crate::model::KIND_FN;
use crate::model::KIND_IFACE;
use crate::model::KIND_IMPL;
use crate::model::KIND_MACRO;
use crate::model::KIND_MOD;
use crate::model::KIND_STRUCT;
use crate::model::KIND_TRAIT;
use crate::model::KIND_TYPE;
use crate::model::KIND_UNION;
use crate::model::KIND_VAR;
use crate::model::Lang;
use crate::model::NONE;
use crate::model::PackedFile;
use crate::model::PackedSite;
use crate::model::PackedSym;
use crate::model::REF_CALL;
use crate::model::REF_IMPORT;
use crate::model::REF_READ;
use crate::model::REF_TYPE;
use crate::model::REF_WRITE;
use crate::model::ROLE_CLOSURE;
use crate::model::ROLE_CONSTRUCTOR;
use crate::model::ROLE_ITEM;
use crate::model::ROLE_LOCAL;
use crate::model::ROLE_METHOD;
use crate::model::ROLE_NESTED;
use crate::model::ROLE_PARAM;
use crate::model::ROLE_RECEIVER;
use crate::model::ROLE_STATIC;
use crate::model::ROLE_VARIANT;
use crate::model::finish;
use crate::model::is_container;

const MAX_SYMBOLS: usize = 100_000;
const MAX_SITES: usize = 400_000;

pub struct Extracted {
    pub file: PackedFile,
    pub unhandled: HashMap<String, u32>,
    pub truncated: bool,
}

struct PendingRecv {
    method: u32,
    name: u32,
    name_byte: u32,
    name_end: u32,
}

struct Ctx<'a> {
    lang: Lang,
    src: &'a str,
    pool: HashMap<String, u32>,
    strings: Vec<String>,
    symbols: Vec<PackedSym>,
    sites: Vec<PackedSite>,
    field_spans: Vec<(u32, u32)>,
    method_spans: Vec<(u32, u32)>,
    def_bytes: HashSetBytes,
    container: u32,
    scope_end: u32,
    stack: Vec<u8>,
    unhandled: HashMap<String, u32>,
    truncated: bool,
    reuse_fn_at: Option<u32>,
    pending_recv: Vec<PendingRecv>,
}

struct HashSetBytes {
    inner: HashMap<u32, ()>,
}

impl HashSetBytes {
    fn new() -> Self {
        Self {
            inner: HashMap::new(),
        }
    }

    fn insert(&mut self, byte: u32) {
        self.inner.insert(byte, ());
    }

    fn contains(&self, byte: u32) -> bool {
        self.inner.contains_key(&byte)
    }
}

pub fn extract_with(parser: &mut Parser, lang: Lang, src: &str) -> Option<Extracted> {
    let tree = parser.parse(src, None)?;
    let mut ctx = Ctx {
        lang,
        src,
        pool: HashMap::new(),
        strings: Vec::new(),
        symbols: Vec::new(),
        sites: Vec::new(),
        field_spans: Vec::new(),
        method_spans: Vec::new(),
        def_bytes: HashSetBytes::new(),
        container: NONE,
        scope_end: u32::try_from(src.len()).unwrap_or(u32::MAX),
        stack: Vec::new(),
        unhandled: HashMap::new(),
        truncated: false,
        reuse_fn_at: None,
        pending_recv: Vec::new(),
    };
    walk(tree.root_node(), &mut ctx);
    link_receivers(&mut ctx);
    let Ctx {
        strings,
        symbols,
        sites,
        field_spans,
        method_spans,
        unhandled,
        truncated,
        src,
        ..
    } = ctx;
    Some(Extracted {
        file: finish(strings, symbols, sites, src, field_spans, method_spans),
        unhandled,
        truncated,
    })
}

fn link_receivers(ctx: &mut Ctx<'_>) {
    let pending = std::mem::take(&mut ctx.pending_recv);
    for item in pending {
        let parent = find_type_symbol(&ctx.symbols, item.name).unwrap_or_else(|| {
            if let Some(existing) = find_receiver(&ctx.symbols, item.name) {
                return existing;
            }
            push_symbol(
                ctx,
                KIND_TYPE,
                ROLE_RECEIVER,
                item.name,
                NONE,
                item.name_byte,
                item.name_byte,
                item.name_end,
                item.name_end,
            )
        });
        if let Some(method) = ctx.symbols.get_mut(item.method as usize) {
            method.parent = parent;
        }
    }
}

fn find_type_symbol(symbols: &[PackedSym], name: u32) -> Option<u32> {
    symbols
        .iter()
        .position(|symbol| {
            symbol.name == name
                && symbol.role != ROLE_RECEIVER
                && matches!(
                    symbol.kind,
                    KIND_STRUCT | KIND_IFACE | KIND_TYPE | KIND_CLASS | KIND_ENUM
                )
        })
        .map(|index| u32::try_from(index).unwrap_or(NONE))
}

fn find_receiver(symbols: &[PackedSym], name: u32) -> Option<u32> {
    symbols
        .iter()
        .position(|symbol| symbol.role == ROLE_RECEIVER && symbol.name == name)
        .map(|index| u32::try_from(index).unwrap_or(NONE))
}

fn walk(node: Node<'_>, ctx: &mut Ctx<'_>) {
    if ctx.truncated || node.is_error() || node.is_missing() {
        return;
    }
    if ctx.symbols.len() >= MAX_SYMBOLS || ctx.sites.len() >= MAX_SITES {
        ctx.truncated = true;
        return;
    }
    let kind = node.kind();
    if is_block(kind) {
        let saved = ctx.scope_end;
        ctx.scope_end = end_byte(node);
        walk_children(node, ctx);
        ctx.scope_end = saved;
        return;
    }
    if try_container(node, ctx) || try_binding(node, ctx) {
        return;
    }
    if is_ident(kind) {
        record_occurrence(node, ctx);
        maybe_ref(node, ctx);
        return;
    }
    if interesting(kind) {
        *ctx.unhandled.entry(kind.to_owned()).or_default() += 1;
    }
    walk_children(node, ctx);
}

fn walk_children(node: Node<'_>, ctx: &mut Ctx<'_>) {
    let count = node.child_count();
    for index in 0..count {
        if let Some(child) = node.child(index) {
            walk(child, ctx);
        }
    }
}

fn try_container(node: Node<'_>, ctx: &mut Ctx<'_>) -> bool {
    // Keyword tokens share a kind string with real nodes (`function`, `module`).
    // A token is not a definition.
    if !node.is_named() {
        return false;
    }
    let kind = node.kind();
    if let Some(at) = ctx.reuse_fn_at
        && at == start_byte(node)
        && is_fn_value(kind)
    {
        ctx.reuse_fn_at = None;
        emit_bare_arrow_param(node, ctx);
        walk_children(node, ctx);
        return true;
    }
    let Some(built) = container_kind(ctx.lang, kind, node) else {
        return false;
    };
    if built.needs_body && node.child_by_field_name("body").is_none() && !built.allow_nobody {
        return false;
    }
    if ctx.lang == Lang::Go && kind == "method_declaration" {
        return go_method(node, ctx);
    }
    let role = fn_role(ctx, built.kind, built.role);
    let (name_id, name_node, name_text_end) = match &built.label {
        Label::Unnamed => {
            let id = intern(ctx, "_");
            (id, None, start_byte(node))
        }
        Label::Impl => {
            let text = impl_label(node, ctx.src);
            let id = intern(ctx, &text);
            let name_at = node
                .child_by_field_name("type")
                .and_then(first_type_ident)
                .unwrap_or(node);
            (id, Some(name_at), end_byte(name_at))
        }
        Label::Declarator => {
            let Some(name_at) = c_function_name(node) else {
                return false;
            };
            let text = node_text(name_at, ctx.src).unwrap_or("_").to_owned();
            let id = intern(ctx, &text);
            (id, Some(name_at), end_byte(name_at))
        }
        Label::Field(field) => {
            let Some(name_at) = node.child_by_field_name(field).and_then(|child| {
                if is_ident(child.kind()) {
                    Some(child)
                } else {
                    first_type_ident(child).or(Some(child))
                }
            }) else {
                if built.kind == KIND_FN && is_fn_value(kind) {
                    let id = intern(ctx, "_");
                    let id_byte = start_byte(node);
                    emit_container(
                        node,
                        ctx,
                        built.kind,
                        ROLE_CLOSURE,
                        id,
                        None,
                        id_byte,
                        id_byte,
                    );
                    return true;
                }
                return false;
            };
            if !is_ident(name_at.kind()) && first_type_ident(name_at).is_none() {
                let text = collapse(node_text(name_at, ctx.src).unwrap_or("_"));
                let id = intern(ctx, &text);
                (id, Some(name_at), end_byte(name_at))
            } else {
                let leaf = if is_ident(name_at.kind()) {
                    name_at
                } else {
                    first_type_ident(name_at).unwrap_or(name_at)
                };
                let text = node_text(leaf, ctx.src).unwrap_or("_").to_owned();
                let id = intern(ctx, &text);
                (id, Some(leaf), end_byte(leaf))
            }
        }
    };
    let name_byte = name_node
        .map(start_byte)
        .unwrap_or_else(|| start_byte(node));
    emit_container(
        node,
        ctx,
        built.kind,
        role,
        name_id,
        name_node,
        name_byte,
        name_text_end,
    );
    true
}

#[allow(clippy::too_many_arguments)]
fn emit_container(
    node: Node<'_>,
    ctx: &mut Ctx<'_>,
    kind: u8,
    role: u8,
    name: u32,
    name_node: Option<Node<'_>>,
    name_byte: u32,
    _name_end: u32,
) {
    let parent = ctx.container;
    let span_start = start_byte(node);
    let span_end = end_byte(node);
    let sig_end = node
        .child_by_field_name("body")
        .map(start_byte)
        .unwrap_or(span_end);
    let id = push_symbol(
        ctx, kind, role, name, parent, name_byte, span_start, span_end, sig_end,
    );
    if let Some(name_node) = name_node {
        ctx.def_bytes.insert(start_byte(name_node));
    } else {
        ctx.def_bytes.insert(name_byte);
    }
    // A variant's body contains fields. Those fields parent to the variant,
    // so a parent walk can step from a field back into the variant.
    if !is_container(kind) && role != ROLE_VARIANT {
        if let Some(name_node) = name_node {
            walk_children_except(node, ctx, start_byte(name_node));
        } else {
            walk_children(node, ctx);
        }
        return;
    }
    let saved_container = ctx.container;
    let saved_end = ctx.scope_end;
    ctx.container = id;
    ctx.scope_end = span_end;
    ctx.stack.push(kind);
    emit_bare_arrow_param(node, ctx);
    if let Some(name_node) = name_node {
        walk_children_except(node, ctx, start_byte(name_node));
    } else {
        walk_children(node, ctx);
    }
    ctx.stack.pop();
    ctx.container = saved_container;
    ctx.scope_end = saved_end;
}

fn go_method(node: Node<'_>, ctx: &mut Ctx<'_>) -> bool {
    let Some(name_node) = node.child_by_field_name("name") else {
        return false;
    };
    let text = node_text(name_node, ctx.src).unwrap_or("_").to_owned();
    let name = intern(ctx, &text);
    let name_byte = start_byte(name_node);
    let span_start = start_byte(node);
    let span_end = end_byte(node);
    let sig_end = node
        .child_by_field_name("body")
        .map(start_byte)
        .unwrap_or(span_end);
    let id = push_symbol(
        ctx,
        KIND_FN,
        ROLE_METHOD,
        name,
        NONE,
        name_byte,
        span_start,
        span_end,
        sig_end,
    );
    ctx.def_bytes.insert(name_byte);
    if let Some((recv_name, recv_byte, recv_end)) = go_receiver(node, ctx) {
        ctx.pending_recv.push(PendingRecv {
            method: id,
            name: recv_name,
            name_byte: recv_byte,
            name_end: recv_end,
        });
    }
    let saved_container = ctx.container;
    let saved_end = ctx.scope_end;
    ctx.container = id;
    ctx.scope_end = span_end;
    ctx.stack.push(KIND_FN);
    walk_children_except(node, ctx, name_byte);
    ctx.stack.pop();
    ctx.container = saved_container;
    ctx.scope_end = saved_end;
    true
}

fn go_receiver(node: Node<'_>, ctx: &mut Ctx<'_>) -> Option<(u32, u32, u32)> {
    let recv = node.child_by_field_name("receiver")?;
    let param = (0..recv.named_child_count())
        .find_map(|index| recv.named_child(u32::try_from(index).unwrap_or(0)))?;
    let ty = param.child_by_field_name("type").unwrap_or(param);
    let ident = first_type_ident(ty)?;
    let text = node_text(ident, ctx.src)?.to_owned();
    let id = intern(ctx, &text);
    Some((id, start_byte(ident), end_byte(ident)))
}

fn try_binding(node: Node<'_>, ctx: &mut Ctx<'_>) -> bool {
    let kind = node.kind();
    if !is_binding_node(ctx.lang, kind) {
        return false;
    }
    if ctx.lang == Lang::Python && try_python_field(node, ctx) {
        return true;
    }
    if ctx.lang == Lang::C && kind == "declaration" && looks_like_function_decl(node) {
        let Some(name_node) = c_decl_function_name(node) else {
            return false;
        };
        let text = node_text(name_node, ctx.src).unwrap_or("_").to_owned();
        let name = intern(ctx, &text);
        let id = push_symbol(
            ctx,
            KIND_FN,
            ROLE_ITEM,
            name,
            ctx.container,
            start_byte(name_node),
            start_byte(node),
            end_byte(node),
            end_byte(node),
        );
        ctx.def_bytes.insert(start_byte(name_node));
        let saved_container = ctx.container;
        let saved_end = ctx.scope_end;
        ctx.container = id;
        ctx.scope_end = end_byte(node);
        ctx.stack.push(KIND_FN);
        walk_children_except(node, ctx, start_byte(name_node));
        ctx.stack.pop();
        ctx.container = saved_container;
        ctx.scope_end = saved_end;
        return true;
    }
    if matches!(kind, "lexical_declaration" | "variable_declaration") {
        return bind_js_declaration(node, ctx);
    }
    if is_function_value_declarator(node) {
        return bind_function_value(node, ctx);
    }
    let (sym_kind, role) = sym_kind_for_binding(ctx, node);
    let mut names = Vec::new();
    collect_binding_names(node, &mut names);
    if names.is_empty() {
        return false;
    }
    let span_end = if matches!(kind, "for_expression" | "for_statement" | "range_clause") {
        end_byte(node)
    } else {
        ctx.scope_end.max(end_byte(node))
    };
    for name_node in names {
        emit_binding(ctx, name_node, sym_kind, role, span_end);
    }
    walk_children(node, ctx);
    true
}

fn bind_js_declaration(node: Node<'_>, ctx: &mut Ctx<'_>) -> bool {
    let (sym_kind, role) = sym_kind_for_binding(ctx, node);
    let mut saw = false;
    let count = node.named_child_count();
    for index in 0..count {
        let Some(child) = node.named_child(u32::try_from(index).unwrap_or(0)) else {
            continue;
        };
        if child.kind() == "variable_declarator" && is_function_value_declarator(child) {
            saw = bind_function_value(child, ctx) || saw;
            continue;
        }
        if child.kind() == "variable_declarator" {
            let mut names = Vec::new();
            if let Some(name) = child.child_by_field_name("name") {
                collect_idents(name, &mut names, 0);
            }
            for name_node in names {
                emit_binding(
                    ctx,
                    name_node,
                    sym_kind,
                    role,
                    ctx.scope_end.max(end_byte(child)),
                );
                saw = true;
            }
            walk_children(child, ctx);
        }
    }
    saw
}

fn bind_function_value(node: Node<'_>, ctx: &mut Ctx<'_>) -> bool {
    let Some(name_node) = node
        .child_by_field_name("name")
        .or_else(|| node.child_by_field_name("pattern"))
    else {
        return false;
    };
    let leaf = if is_ident(name_node.kind()) {
        name_node
    } else {
        match first_ident(name_node) {
            Some(leaf) => leaf,
            None => return false,
        }
    };
    let text = node_text(leaf, ctx.src).unwrap_or("_").to_owned();
    let name = intern(ctx, &text);
    let value = node.child_by_field_name("value");
    let span_node = value.unwrap_or(node);
    let role = if ctx.stack.last().copied() == Some(KIND_FN) {
        ROLE_NESTED
    } else if in_type_scope(ctx) {
        ROLE_METHOD
    } else {
        ROLE_ITEM
    };
    let id = push_symbol(
        ctx,
        KIND_FN,
        role,
        name,
        ctx.container,
        start_byte(leaf),
        start_byte(span_node),
        end_byte(span_node),
        value.map(start_byte).unwrap_or_else(|| start_byte(node)),
    );
    ctx.def_bytes.insert(start_byte(leaf));
    if let Some(value) = value {
        let saved_container = ctx.container;
        let saved_end = ctx.scope_end;
        ctx.container = id;
        ctx.scope_end = end_byte(value);
        ctx.stack.push(KIND_FN);
        ctx.reuse_fn_at = Some(start_byte(value));
        walk(value, ctx);
        ctx.stack.pop();
        ctx.container = saved_container;
        ctx.scope_end = saved_end;
    }
    true
}

fn emit_bare_arrow_param(node: Node<'_>, ctx: &mut Ctx<'_>) {
    if node.kind() != "arrow_function" {
        return;
    }
    let Some(param) = node.child_by_field_name("parameter") else {
        return;
    };
    if is_ident(param.kind()) {
        emit_binding(ctx, param, KIND_VAR, ROLE_PARAM, ctx.scope_end);
    }
}

fn emit_binding(ctx: &mut Ctx<'_>, name_node: Node<'_>, sym_kind: u8, role: u8, span_end: u32) {
    if !is_ident(name_node.kind()) {
        return;
    }
    let text = node_text(name_node, ctx.src).unwrap_or("_");
    if text == "_" || text == "self" || text == "cls" {
        ctx.def_bytes.insert(start_byte(name_node));
        return;
    }
    let name = intern(ctx, text);
    let id = push_symbol(
        ctx,
        sym_kind,
        role,
        name,
        ctx.container,
        start_byte(name_node),
        start_byte(name_node),
        end_byte(name_node),
        end_byte(name_node),
    );
    if let Some(symbol) = ctx.symbols.get_mut(id as usize) {
        symbol.scope_end = span_end.max(symbol.span_end);
    }
    ctx.def_bytes.insert(start_byte(name_node));
}

fn sym_kind_for_binding(ctx: &Ctx<'_>, node: Node<'_>) -> (u8, u8) {
    let kind = node.kind();
    let role = binding_role(ctx, kind);
    if ctx.lang == Lang::Java && kind == "field_declaration" {
        return (KIND_FIELD, ROLE_ITEM);
    }
    if matches!(ctx.lang, Lang::JavaScript | Lang::TypeScript | Lang::Tsx)
        && kind == "lexical_declaration"
        && keyword_is(node, ctx.src, "const")
        && ctx.stack.last().copied() != Some(KIND_FN)
    {
        return (KIND_CONST, ROLE_ITEM);
    }
    if ctx.lang == Lang::Go && kind == "const_spec" && ctx.stack.last().copied() != Some(KIND_FN) {
        return (KIND_CONST, ROLE_ITEM);
    }
    (KIND_VAR, role)
}

fn keyword_is(node: Node<'_>, src: &str, keyword: &str) -> bool {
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

fn walk_children_except(node: Node<'_>, ctx: &mut Ctx<'_>, skip_start: u32) {
    let count = node.child_count();
    for index in 0..count {
        if let Some(child) = node.child(index) {
            if start_byte(child) == skip_start && end_byte(child) <= skip_start.saturating_add(512)
            {
                // Skip the name leaf, still walk a wide node that merely starts there.
                if is_ident(child.kind()) {
                    continue;
                }
            }
            walk(child, ctx);
        }
    }
}

fn maybe_ref(node: Node<'_>, ctx: &mut Ctx<'_>) {
    let start = start_byte(node);
    if ctx.def_bytes.contains(start) {
        return;
    }
    let Some(text) = node_text(node, ctx.src) else {
        return;
    };
    if text.is_empty() || text == "_" {
        return;
    }
    let name = intern(ctx, text);
    let ref_kind = classify_ref(node);
    ctx.sites.push(PackedSite {
        origin: ctx.container,
        name,
        ref_kind,
        pad: [0; 3],
        start,
        end: end_byte(node),
        target: NONE,
    });
}

fn classify_ref(node: Node<'_>) -> u8 {
    if is_call_leaf(node) {
        return REF_CALL;
    }
    if node.kind() == "type_identifier" {
        return REF_TYPE;
    }
    if has_import_ancestor(node) {
        return REF_IMPORT;
    }
    if is_write_target(node) {
        return REF_WRITE;
    }
    REF_READ
}

fn is_call_leaf(node: Node<'_>) -> bool {
    let mut cursor = node;
    for _ in 0..8 {
        let Some(parent) = cursor.parent() else {
            return false;
        };
        if is_call_node(parent.kind()) {
            let callee = parent
                .child_by_field_name("function")
                .or_else(|| parent.child_by_field_name("name"));
            if let Some(callee) = callee {
                return callee.start_byte() <= node.start_byte()
                    && node.end_byte() <= callee.end_byte()
                    && trailing_ident_end(callee) == end_byte(node);
            }
        }
        if !is_path_node(parent.kind()) {
            return false;
        }
        cursor = parent;
    }
    false
}

fn trailing_ident_end(node: Node<'_>) -> u32 {
    if is_ident(node.kind()) {
        return end_byte(node);
    }
    if let Some(field) = node
        .child_by_field_name("field")
        .or_else(|| node.child_by_field_name("name"))
        .or_else(|| node.child_by_field_name("attribute"))
        .or_else(|| node.child_by_field_name("property"))
    {
        return trailing_ident_end(field);
    }
    let mut last = end_byte(node);
    let count = node.named_child_count();
    for index in 0..count {
        if let Some(child) = node.named_child(u32::try_from(index).unwrap_or(0))
            && (is_ident(child.kind()) || is_path_node(child.kind()))
        {
            last = trailing_ident_end(child);
        }
    }
    last
}

fn is_call_node(kind: &str) -> bool {
    matches!(
        kind,
        "call_expression" | "call" | "method_invocation" | "macro_invocation"
    )
}

fn is_path_node(kind: &str) -> bool {
    matches!(
        kind,
        "scoped_identifier"
            | "field_expression"
            | "attribute"
            | "member_expression"
            | "selector_expression"
            | "navigation_expression"
            | "qualified_identifier"
    )
}

fn has_import_ancestor(node: Node<'_>) -> bool {
    let mut cursor = node;
    for _ in 0..12 {
        let Some(parent) = cursor.parent() else {
            return false;
        };
        if matches!(
            parent.kind(),
            "use_declaration"
                | "use_as_clause"
                | "import_statement"
                | "import_from_statement"
                | "import_spec"
                | "import_declaration"
                | "export_statement"
        ) {
            return parent.kind() != "export_statement";
        }
        cursor = parent;
    }
    false
}

fn is_write_target(node: Node<'_>) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    if !matches!(
        parent.kind(),
        "assignment_expression"
            | "augmented_assignment_expression"
            | "assignment"
            | "augmented_assignment"
            | "assign_expression"
    ) {
        return false;
    }
    parent.child_by_field_name("left").is_some_and(|left| {
        left.start_byte() <= node.start_byte() && node.end_byte() <= left.end_byte()
    })
}

struct Built {
    kind: u8,
    role: u8,
    label: Label,
    needs_body: bool,
    allow_nobody: bool,
}

enum Label {
    Field(&'static str),
    Impl,
    Unnamed,
    Declarator,
}

fn container_kind(lang: Lang, kind: &str, node: Node<'_>) -> Option<Built> {
    let item = |kind| Built {
        kind,
        role: ROLE_ITEM,
        label: Label::Field("name"),
        needs_body: false,
        allow_nobody: true,
    };
    Some(match (lang, kind) {
        (Lang::Rust, "function_item" | "function_signature_item") => item(KIND_FN),
        (Lang::Rust, "struct_item") => item(KIND_STRUCT),
        (Lang::Rust, "enum_item") => item(KIND_ENUM),
        (Lang::Rust, "union_item") => item(KIND_UNION),
        (Lang::Rust, "trait_item") => item(KIND_TRAIT),
        (Lang::Rust, "impl_item") => Built {
            kind: KIND_IMPL,
            role: ROLE_ITEM,
            label: Label::Impl,
            needs_body: false,
            allow_nobody: true,
        },
        (Lang::Rust, "type_item") => item(KIND_TYPE),
        (Lang::Rust, "mod_item") => item(KIND_MOD),
        (Lang::Rust, "enum_variant") => Built {
            kind: KIND_FIELD,
            role: ROLE_VARIANT,
            label: Label::Field("name"),
            needs_body: false,
            allow_nobody: true,
        },
        (Lang::Rust, "field_declaration") => Built {
            kind: KIND_FIELD,
            role: ROLE_ITEM,
            label: Label::Field("name"),
            needs_body: false,
            allow_nobody: true,
        },
        (Lang::Rust, "const_item" | "static_item") => item(KIND_CONST),
        (Lang::Rust, "macro_definition") => item(KIND_MACRO),
        (Lang::Rust, "closure_expression") => Built {
            kind: KIND_FN,
            role: ROLE_CLOSURE,
            label: Label::Unnamed,
            needs_body: false,
            allow_nobody: true,
        },
        (Lang::Python, "function_definition") => item(KIND_FN),
        (Lang::Python, "class_definition") => item(KIND_CLASS),
        (
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx,
            "function_declaration" | "generator_function_declaration",
        ) => item(KIND_FN),
        (
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx,
            "method_definition" | "method_signature",
        ) => Built {
            kind: KIND_FN,
            role: ROLE_METHOD,
            label: Label::Field("name"),
            needs_body: false,
            allow_nobody: true,
        },
        (
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx,
            "class_declaration" | "abstract_class_declaration",
        ) => item(KIND_CLASS),
        (Lang::TypeScript | Lang::Tsx, "interface_declaration") => item(KIND_IFACE),
        (Lang::TypeScript | Lang::Tsx, "type_alias_declaration") => item(KIND_TYPE),
        (Lang::TypeScript | Lang::Tsx, "enum_declaration") => item(KIND_ENUM),
        (Lang::TypeScript | Lang::Tsx, "internal_module" | "module" | "ambient_declaration") => {
            item(KIND_MOD)
        }
        (
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx,
            "public_field_definition" | "property_signature" | "property_definition",
        ) => Built {
            kind: KIND_FIELD,
            role: ROLE_ITEM,
            label: Label::Field("name"),
            needs_body: false,
            allow_nobody: true,
        },
        (
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx,
            "arrow_function" | "function_expression" | "generator_function",
        ) => Built {
            kind: KIND_FN,
            role: ROLE_CLOSURE,
            label: Label::Unnamed,
            needs_body: false,
            allow_nobody: true,
        },
        (Lang::Go, "function_declaration") => item(KIND_FN),
        (Lang::Go, "method_declaration") => Built {
            kind: KIND_FN,
            role: ROLE_METHOD,
            label: Label::Field("name"),
            needs_body: false,
            allow_nobody: true,
        },
        (Lang::Go, "func_literal") => Built {
            kind: KIND_FN,
            role: ROLE_CLOSURE,
            label: Label::Unnamed,
            needs_body: false,
            allow_nobody: true,
        },
        (Lang::Go, "type_spec") => go_type_spec(node)?,
        (Lang::Go, "field_declaration") => Built {
            kind: KIND_FIELD,
            role: ROLE_ITEM,
            label: Label::Field("name"),
            needs_body: false,
            allow_nobody: true,
        },
        (Lang::Java, "class_declaration" | "record_declaration") => item(KIND_CLASS),
        (Lang::Java, "interface_declaration" | "annotation_type_declaration") => item(KIND_IFACE),
        (Lang::Java, "enum_declaration") => item(KIND_ENUM),
        (Lang::Java, "method_declaration") => Built {
            kind: KIND_FN,
            role: ROLE_METHOD,
            label: Label::Field("name"),
            needs_body: false,
            allow_nobody: true,
        },
        (Lang::Java, "constructor_declaration") => Built {
            kind: KIND_FN,
            role: ROLE_CONSTRUCTOR,
            label: Label::Field("name"),
            needs_body: false,
            allow_nobody: true,
        },
        (Lang::Java, "enum_constant") => Built {
            kind: KIND_FIELD,
            role: ROLE_VARIANT,
            label: Label::Field("name"),
            needs_body: false,
            allow_nobody: true,
        },
        (Lang::C, "function_definition") => Built {
            kind: KIND_FN,
            role: ROLE_ITEM,
            label: Label::Declarator,
            needs_body: true,
            allow_nobody: false,
        },
        (Lang::C, "struct_specifier") => {
            node.child_by_field_name("body")?;
            item(KIND_STRUCT)
        }
        (Lang::C, "enum_specifier") => {
            node.child_by_field_name("body")?;
            item(KIND_ENUM)
        }
        (Lang::C, "union_specifier") => {
            node.child_by_field_name("body")?;
            item(KIND_UNION)
        }
        (Lang::C, "type_definition") => item(KIND_TYPE),
        _ => return None,
    })
}

fn go_type_spec(node: Node<'_>) -> Option<Built> {
    let ty = node.child_by_field_name("type")?;
    let kind = match ty.kind() {
        "struct_type" => KIND_STRUCT,
        "interface_type" => KIND_IFACE,
        _ => KIND_TYPE,
    };
    Some(Built {
        kind,
        role: ROLE_ITEM,
        label: Label::Field("name"),
        needs_body: false,
        allow_nobody: true,
    })
}

fn fn_role(ctx: &Ctx<'_>, kind: u8, role: u8) -> u8 {
    if kind != KIND_FN {
        if kind == KIND_CONST && ctx.stack.last().copied() == Some(KIND_FN) {
            return ROLE_LOCAL;
        }
        if role == ROLE_ITEM && ctx.stack.contains(&KIND_IMPL) {
            return role;
        }
        return role;
    }
    if role == ROLE_CLOSURE || role == ROLE_METHOD || role == ROLE_CONSTRUCTOR {
        return role;
    }
    if ctx.stack.last().copied() == Some(KIND_FN) {
        return ROLE_NESTED;
    }
    if ctx
        .stack
        .iter()
        .rev()
        .any(|kind| matches!(*kind, KIND_IMPL | KIND_TRAIT | KIND_CLASS | KIND_IFACE))
    {
        return ROLE_METHOD;
    }
    ROLE_ITEM
}

fn is_binding_node(lang: Lang, kind: &str) -> bool {
    match lang {
        Lang::Rust => matches!(kind, "let_declaration" | "parameter" | "for_expression"),
        Lang::Python => matches!(
            kind,
            "assignment" | "annotated_assignment" | "parameters" | "for_statement"
        ),
        Lang::JavaScript | Lang::TypeScript | Lang::Tsx => matches!(
            kind,
            "lexical_declaration" | "variable_declaration" | "formal_parameters"
        ),
        Lang::Go => matches!(
            kind,
            "parameter_declaration"
                | "short_var_declaration"
                | "var_spec"
                | "const_spec"
                | "range_clause"
        ),
        Lang::Java => matches!(
            kind,
            "formal_parameter"
                | "spread_parameter"
                | "local_variable_declaration"
                | "field_declaration"
                | "lambda_expression"
        ),
        Lang::C => matches!(kind, "parameter_declaration" | "declaration"),
    }
}

fn is_function_value_declarator(node: Node<'_>) -> bool {
    let Some(value) = node.child_by_field_name("value") else {
        return false;
    };
    is_fn_value(value.kind())
}

fn is_fn_value(kind: &str) -> bool {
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

fn binding_role(ctx: &Ctx<'_>, kind: &str) -> u8 {
    if matches!(
        kind,
        "parameter"
            | "parameters"
            | "formal_parameters"
            | "formal_parameter"
            | "spread_parameter"
            | "parameter_declaration"
            | "required_parameter"
            | "optional_parameter"
            | "rest_parameter"
    ) {
        return ROLE_PARAM;
    }
    if ctx.lang == Lang::C && kind == "parameter_declaration" {
        return ROLE_PARAM;
    }
    ROLE_LOCAL
}

fn collect_binding_names<'a>(node: Node<'a>, out: &mut Vec<Node<'a>>) {
    match node.kind() {
        "let_declaration" | "parameter" | "for_expression" | "for_statement" => {
            if let Some(pattern) = node
                .child_by_field_name("pattern")
                .or_else(|| node.child_by_field_name("left"))
                .or_else(|| node.child_by_field_name("name"))
                && !is_assign_target_skip(pattern.kind())
            {
                collect_idents(pattern, out, 0);
            }
        }
        "assignment" | "annotated_assignment" => {
            if let Some(left) = node.child_by_field_name("left")
                && !is_assign_target_skip(left.kind())
            {
                collect_idents(left, out, 0);
            }
        }
        "parameters"
        | "formal_parameters"
        | "formal_parameter"
        | "spread_parameter"
        | "parameter_declaration"
        | "local_variable_declaration"
        | "field_declaration"
        | "short_var_declaration"
        | "var_spec"
        | "const_spec"
        | "range_clause"
        | "declaration" => {
            if matches!(node.kind(), "parameters" | "formal_parameters") {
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
                        // typed_parameter and friends keep the type as a later sibling.
                        // first_ident stops at the first identifier and does not walk type nodes.
                        out.push(name);
                    }
                }
                return;
            }
            if node.kind() == "declaration" {
                if let Some(declarator) = node.child_by_field_name("declarator") {
                    declarator_names(declarator, out);
                }
                return;
            }
            if matches!(
                node.kind(),
                "local_variable_declaration" | "field_declaration"
            ) {
                let count = node.named_child_count();
                for index in 0..count {
                    if let Some(child) = node.named_child(u32::try_from(index).unwrap_or(0))
                        && child.kind() == "variable_declarator"
                        && let Some(name) = child.child_by_field_name("name")
                    {
                        collect_idents(name, out, 0);
                    }
                }
                return;
            }
            if let Some(name) = node
                .child_by_field_name("name")
                .or_else(|| node.child_by_field_name("declarator"))
                .or_else(|| node.child_by_field_name("left"))
                .or_else(|| node.child_by_field_name("pattern"))
            {
                if node.kind() == "parameter_declaration" {
                    declarator_names(name, out);
                } else {
                    collect_idents(name, out, 0);
                }
                return;
            }
            let count = node.named_child_count();
            for index in 0..count {
                if let Some(child) = node.named_child(u32::try_from(index).unwrap_or(0)) {
                    if matches!(
                        child.kind(),
                        "type_identifier"
                            | "primitive_type"
                            | "sized_type_specifier"
                            | "type"
                            | "struct_specifier"
                            | "enum_specifier"
                            | "union_specifier"
                    ) {
                        continue;
                    }
                    if matches!(child.kind(), "variable_declarator" | "init_declarator") {
                        if let Some(name) = child
                            .child_by_field_name("name")
                            .or_else(|| child.child_by_field_name("declarator"))
                        {
                            declarator_names(name, out);
                        }
                        continue;
                    }
                    collect_idents(child, out, 0);
                }
            }
        }
        "lambda_expression" => {
            if let Some(params) = node.child_by_field_name("parameters") {
                collect_binding_names(params, out);
            }
        }
        _ => {}
    }
}

fn declarator_names<'a>(node: Node<'a>, out: &mut Vec<Node<'a>>) {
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

fn looks_like_function_decl(node: Node<'_>) -> bool {
    node.child_by_field_name("declarator")
        .is_some_and(|decl| looks_like_function(decl).is_some())
}

fn c_decl_function_name(node: Node<'_>) -> Option<Node<'_>> {
    looks_like_function(node.child_by_field_name("declarator")?)
}

fn c_function_name(node: Node<'_>) -> Option<Node<'_>> {
    looks_like_function(node.child_by_field_name("declarator")?)
}

fn looks_like_function(decl: Node<'_>) -> Option<Node<'_>> {
    match decl.kind() {
        "function_declarator" => ident_under_pointers(decl.child_by_field_name("declarator")?),
        "parenthesized_declarator" | "attributed_declarator" => {
            looks_like_function(decl.child_by_field_name("declarator")?)
        }
        "pointer_declarator" => None,
        _ => None,
    }
}

fn ident_under_pointers(node: Node<'_>) -> Option<Node<'_>> {
    match node.kind() {
        "identifier" => Some(node),
        "pointer_declarator" | "parenthesized_declarator" | "attributed_declarator" => {
            ident_under_pointers(node.child_by_field_name("declarator")?)
        }
        _ => None,
    }
}

fn is_assign_target_skip(kind: &str) -> bool {
    matches!(
        kind,
        "attribute"
            | "subscript"
            | "member_expression"
            | "field_expression"
            | "selector_expression"
    )
}

fn collect_idents<'a>(node: Node<'a>, out: &mut Vec<Node<'a>>, depth: usize) {
    if depth > 16 {
        return;
    }
    match node.kind() {
        "identifier"
        | "field_identifier"
        | "shorthand_property_identifier"
        | "shorthand_property_identifier_pattern" => out.push(node),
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

fn first_ident(node: Node<'_>) -> Option<Node<'_>> {
    let mut names = Vec::new();
    collect_idents(node, &mut names, 0);
    names.into_iter().next()
}

fn first_type_ident(node: Node<'_>) -> Option<Node<'_>> {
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

fn impl_label(node: Node<'_>, src: &str) -> String {
    let ty = node
        .child_by_field_name("type")
        .and_then(|child| node_text(child, src))
        .unwrap_or("_");
    let tr = node
        .child_by_field_name("trait")
        .and_then(|child| node_text(child, src));
    let label = match tr {
        Some(tr) => format!("{} for {}", collapse(tr), collapse(ty)),
        None => collapse(ty),
    };
    if label.chars().count() > 120 {
        label.chars().take(120).collect()
    } else {
        label
    }
}

fn collapse(text: &str) -> String {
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

fn try_python_field(node: Node<'_>, ctx: &mut Ctx<'_>) -> bool {
    let kind = node.kind();
    if !matches!(kind, "assignment" | "annotated_assignment") {
        return false;
    }
    let Some(left) = node.child_by_field_name("left") else {
        return false;
    };
    if left.kind() == "attribute" {
        let Some(object) = left.child_by_field_name("object") else {
            return false;
        };
        if node_text(object, ctx.src) != Some("self") && node_text(object, ctx.src) != Some("cls") {
            return false;
        }
        let Some(attr) = left.child_by_field_name("attribute") else {
            return false;
        };
        if !is_ident(attr.kind()) {
            return false;
        }
        let Some(class_id) = enclosing_kind(ctx, KIND_CLASS) else {
            return false;
        };
        emit_named_field(ctx, attr, class_id);
        walk_children(node, ctx);
        return true;
    }
    if left.kind() == "identifier" && container_kind_now(ctx) == Some(KIND_CLASS) {
        emit_named_field(ctx, left, ctx.container);
        walk_children(node, ctx);
        return true;
    }
    false
}

fn emit_named_field(ctx: &mut Ctx<'_>, name_node: Node<'_>, parent: u32) {
    let Some(text) = node_text(name_node, ctx.src) else {
        return;
    };
    if text == "_" || text == "self" || text == "cls" {
        ctx.def_bytes.insert(start_byte(name_node));
        return;
    }
    let name = intern(ctx, text);
    let start = start_byte(name_node);
    let end = end_byte(name_node);
    let saved = ctx.container;
    ctx.container = parent;
    push_symbol(
        ctx, KIND_FIELD, ROLE_ITEM, name, parent, start, start, end, end,
    );
    ctx.container = saved;
    ctx.def_bytes.insert(start);
}

fn container_kind_now(ctx: &Ctx<'_>) -> Option<u8> {
    ctx.symbols
        .get(ctx.container as usize)
        .map(|symbol| symbol.kind)
}

fn enclosing_kind(ctx: &Ctx<'_>, kind: u8) -> Option<u32> {
    let mut cur = ctx.container;
    for _ in 0..64 {
        if cur == NONE {
            return None;
        }
        let symbol = ctx.symbols.get(cur as usize)?;
        if symbol.kind == kind {
            return Some(cur);
        }
        cur = symbol.parent;
    }
    None
}

fn record_occurrence(node: Node<'_>, ctx: &mut Ctx<'_>) {
    let Some(role) = occurrence_role(node) else {
        return;
    };
    let start = start_byte(node);
    let end = end_byte(node);
    if end <= start {
        return;
    }
    match role {
        Occur::Field => ctx.field_spans.push((start, end)),
        Occur::Method => ctx.method_spans.push((start, end)),
    }
}

enum Occur {
    Field,
    Method,
}

fn occurrence_role(node: Node<'_>) -> Option<Occur> {
    match node.kind() {
        "field_identifier" => Some(rust_field_role(node)),
        "property_identifier" => property_role(node),
        "identifier" => python_attribute_role(node),
        _ => None,
    }
}

fn rust_field_role(node: Node<'_>) -> Occur {
    match node.parent() {
        Some(parent)
            if parent.kind() == "field_expression"
                && named_child(parent, "field", node)
                && is_call_target(parent) =>
        {
            Occur::Method
        }
        _ => Occur::Field,
    }
}

fn python_attribute_role(node: Node<'_>) -> Option<Occur> {
    let parent = node.parent()?;
    if parent.kind() != "attribute" || !named_child(parent, "attribute", node) {
        return None;
    }
    Some(if is_call_target(parent) {
        Occur::Method
    } else {
        Occur::Field
    })
}

fn property_role(node: Node<'_>) -> Option<Occur> {
    let Some(parent) = node.parent() else {
        return Some(Occur::Field);
    };
    match parent.kind() {
        "method_definition" | "method_signature" | "abstract_method_signature" => None,
        "member_expression" | "decorator_member_expression" => {
            if !named_child(parent, "property", node) {
                return None;
            }
            Some(if is_call_target(parent) {
                Occur::Method
            } else {
                Occur::Field
            })
        }
        _ => Some(Occur::Field),
    }
}

fn named_child(parent: Node<'_>, field: &str, node: Node<'_>) -> bool {
    parent.child_by_field_name(field) == Some(node)
}

fn is_call_target(expr: Node<'_>) -> bool {
    let Some(parent) = expr.parent() else {
        return false;
    };
    let function = parent.child_by_field_name("function");
    matches!(
        parent.kind(),
        "call_expression" | "call" | "generic_function"
    ) && function == Some(expr)
}

fn in_type_scope(ctx: &Ctx<'_>) -> bool {
    ctx.stack.iter().rev().any(|kind| {
        matches!(
            *kind,
            KIND_CLASS | KIND_IFACE | KIND_IMPL | KIND_TRAIT | KIND_ENUM
        )
    }) && ctx.stack.last().copied() != Some(KIND_FN)
}

#[allow(clippy::too_many_arguments)]
fn push_symbol(
    ctx: &mut Ctx<'_>,
    kind: u8,
    role: u8,
    name: u32,
    parent: u32,
    name_byte: u32,
    span_start: u32,
    span_end: u32,
    sig_end: u32,
) -> u32 {
    // A const item inside a function is addressed as a var. The role records
    // that it was a const or a static.
    let (kind, role) = if kind == KIND_CONST && ctx.stack.last().copied() == Some(KIND_FN) {
        let role = if role == ROLE_STATIC {
            ROLE_STATIC
        } else {
            ROLE_LOCAL
        };
        (KIND_VAR, role)
    } else if kind == KIND_CONST && role == ROLE_ITEM && ctx.lang == Lang::Rust {
        (KIND_CONST, role)
    } else {
        (kind, role)
    };
    let id = u32::try_from(ctx.symbols.len()).unwrap_or(NONE);
    let span_end = span_end.max(name_byte.saturating_add(1));
    ctx.symbols.push(PackedSym {
        kind,
        role,
        pad: 0,
        name,
        parent,
        name_byte,
        span_start,
        span_end,
        scope_end: span_end,
        sig_end,
    });
    id
}

fn intern(ctx: &mut Ctx<'_>, text: &str) -> u32 {
    if let Some(id) = ctx.pool.get(text) {
        return *id;
    }
    let id = u32::try_from(ctx.strings.len()).unwrap_or(NONE);
    ctx.strings.push(text.to_owned());
    ctx.pool.insert(text.to_owned(), id);
    id
}

fn node_text<'a>(node: Node<'_>, src: &'a str) -> Option<&'a str> {
    node.utf8_text(src.as_bytes()).ok()
}

fn start_byte(node: Node<'_>) -> u32 {
    u32::try_from(node.start_byte()).unwrap_or(u32::MAX)
}

fn end_byte(node: Node<'_>) -> u32 {
    u32::try_from(node.end_byte()).unwrap_or(u32::MAX)
}

fn is_block(kind: &str) -> bool {
    matches!(
        kind,
        "block"
            | "statement_block"
            | "compound_statement"
            | "declaration_list"
            | "field_declaration_list"
    )
}

fn is_ident(kind: &str) -> bool {
    matches!(
        kind,
        "identifier"
            | "field_identifier"
            | "property_identifier"
            | "type_identifier"
            | "shorthand_property_identifier"
            | "shorthand_property_identifier_pattern"
    )
}

fn interesting(kind: &str) -> bool {
    let lower = kind.to_ascii_lowercase();
    [
        "function",
        "method",
        "class",
        "struct",
        "enum",
        "interface",
        "trait",
        "impl",
        "module",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::extract_with;
    use crate::model::KIND_FN;
    use crate::model::KIND_VAR;
    use crate::model::Lang;
    use crate::model::REF_CALL;
    use std::collections::HashMap;
    use std::collections::HashSet;

    use crate::model::ROLE_CLOSURE;
    use crate::model::ROLE_PARAM;
    use crate::model::address;
    use crate::model::innermost;
    use crate::model::innermost_linear;
    use crate::model::innermost_scope;
    use crate::model::line_col;
    use crate::model::resolve_name;
    use crate::model::scope_span_order;
    use crate::model::tightest_scope;
    use tree_sitter::Parser;

    fn parse(lang: Lang, src: &str) -> crate::model::PackedFile {
        let mut parser = Parser::new();
        parser.set_language(&lang.grammar()).expect("language");
        extract_with(&mut parser, lang, src).expect("parsed").file
    }

    fn named<'a>(
        file: &'a crate::model::PackedFile,
        name: &str,
    ) -> Vec<&'a crate::model::PackedSym> {
        file.symbols
            .iter()
            .filter(|symbol| file.strings[symbol.name as usize] == name)
            .collect()
    }

    #[test]
    fn rust_design_snippet_addresses_match_the_note() {
        let src = "fn parse(src: &str) {\n    let name = \"x\";\n    fn inner() {\n        let name = \"y\";\n    }\n}\n";
        let file = parse(Lang::Rust, src);
        let parse_sym = named(&file, "parse")
            .into_iter()
            .find(|symbol| symbol.kind == KIND_FN)
            .expect("parse");
        let parse_id = file
            .symbols
            .iter()
            .position(|symbol| std::ptr::eq(symbol, parse_sym))
            .unwrap() as u32;
        assert_eq!(address(&file, parse_id), "#sym/fn:parse@b3");
        let outer = named(&file, "name")
            .into_iter()
            .find(|symbol| symbol.kind == KIND_VAR && symbol.name_byte == 30)
            .expect("outer name");
        let outer_id = file
            .symbols
            .iter()
            .position(|symbol| std::ptr::eq(symbol, outer))
            .unwrap() as u32;
        assert_eq!(address(&file, outer_id), "#sym/fn:parse@b3/var:name@b30");
        let inner = named(&file, "inner")
            .into_iter()
            .find(|symbol| symbol.kind == KIND_FN)
            .expect("inner");
        let inner_id = file
            .symbols
            .iter()
            .position(|symbol| std::ptr::eq(symbol, inner))
            .unwrap() as u32;
        assert_eq!(address(&file, inner_id), "#sym/fn:parse@b3/fn:inner@b49");
        let inner_name = named(&file, "name")
            .into_iter()
            .find(|symbol| symbol.kind == KIND_VAR && symbol.name_byte == 71)
            .expect("inner name");
        let inner_name_id = file
            .symbols
            .iter()
            .position(|symbol| std::ptr::eq(symbol, inner_name))
            .unwrap() as u32;
        assert_eq!(
            address(&file, inner_name_id),
            "#sym/fn:parse@b3/fn:inner@b49/var:name@b71"
        );
        assert_eq!(line_col(src, &file.newlines, 30), (2, 9));
        let src_param = named(&file, "src");
        assert_eq!(src_param.len(), 1);
        assert_eq!(src_param[0].kind, KIND_VAR);
    }

    #[test]
    fn rust_call_resolves_inside_the_file() {
        let src = "fn caller() { target(); }\nfn target() {}\n";
        let file = parse(Lang::Rust, src);
        let call = file
            .sites
            .iter()
            .find(|site| site.ref_kind == REF_CALL && file.strings[site.name as usize] == "target")
            .expect("call");
        let target = resolve_name(&file, call.name, call.start).expect("resolved");
        assert_eq!(
            file.strings[file.symbols[target as usize].name as usize],
            "target"
        );
        assert_eq!(file.symbols[target as usize].kind, KIND_FN);
    }

    #[test]
    fn python_nested_function_and_class_method() {
        let src = "class Box:\n    def hello(self, name):\n        value = name\n        def inner():\n            return value\n";
        let file = parse(Lang::Python, src);
        let hello = named(&file, "hello").into_iter().next().expect("hello");
        assert_eq!(hello.kind, KIND_FN);
        let parent = &file.symbols[hello.parent as usize];
        assert_eq!(file.strings[parent.name as usize], "Box");
        let inner = named(&file, "inner").into_iter().next().expect("inner");
        let inner_parent = &file.symbols[inner.parent as usize];
        assert_eq!(file.strings[inner_parent.name as usize], "hello");
        assert!(
            named(&file, "value")
                .iter()
                .any(|symbol| symbol.kind == KIND_VAR)
        );
        assert!(
            named(&file, "name")
                .iter()
                .any(|symbol| symbol.kind == KIND_VAR)
        );
    }

    fn colliding_bytes(file: &crate::model::PackedFile) -> Vec<(u32, Vec<String>)> {
        let mut groups: HashMap<u32, Vec<String>> = HashMap::new();
        for symbol in &file.symbols {
            groups.entry(symbol.name_byte).or_default().push(format!(
                "{}:{}:{}",
                crate::model::kind_name(symbol.kind),
                crate::model::role_name(symbol.role),
                file.strings[symbol.name as usize]
            ));
        }
        let mut out: Vec<_> = groups
            .into_iter()
            .filter(|(_, names)| names.len() > 1)
            .collect();
        out.sort_by_key(|(byte, _)| *byte);
        out
    }

    fn assert_addresses_unique(file: &crate::model::PackedFile) {
        let mut seen = HashSet::new();
        for index in 0..file.symbols.len() {
            let addr = address(file, u32::try_from(index).unwrap_or(crate::model::NONE));
            assert!(seen.insert(addr.clone()), "duplicate address {addr}");
        }
    }

    #[test]
    fn javascript_unparenthesized_arrow_shares_its_start_byte() {
        let file = parse(Lang::JavaScript, "items.map(x => x + 1);\n");
        let collisions = colliding_bytes(&file);
        assert!(
            !collisions.is_empty(),
            "expected a shared name byte, symbols {:?}",
            dump_symbols(&file)
        );
        let shares_closure_and_param = collisions.iter().any(|(_, names)| {
            names.iter().any(|name| name.starts_with("fn:closure:"))
                && names.iter().any(|name| name.starts_with("var:param:"))
        });
        assert!(
            shares_closure_and_param,
            "collisions {collisions:?} symbols {:?}",
            dump_symbols(&file)
        );
        assert_addresses_unique(&file);
        let named_arrow = parse(Lang::JavaScript, "const f = x => x + 1;\n");
        assert!(
            colliding_bytes(&named_arrow).is_empty(),
            "a named arrow reuses the binding, {:?}",
            dump_symbols(&named_arrow)
        );
        assert!(
            named(&named_arrow, "f")
                .iter()
                .any(|symbol| symbol.kind == KIND_FN)
        );
        assert!(
            named(&named_arrow, "x")
                .iter()
                .any(|symbol| symbol.kind == KIND_VAR && symbol.role == ROLE_PARAM)
        );
        let parenthesized = parse(Lang::JavaScript, "items.map((x) => x + 1);\n");
        assert!(
            colliding_bytes(&parenthesized).is_empty(),
            "parentheses move the parameter off the arrow's first byte, {:?}",
            dump_symbols(&parenthesized)
        );
        assert_addresses_unique(&parenthesized);
        assert!(
            named(&parenthesized, "_")
                .iter()
                .any(|symbol| symbol.role == ROLE_CLOSURE)
        );
        assert!(
            named(&parenthesized, "x")
                .iter()
                .any(|symbol| symbol.role == ROLE_PARAM)
        );
        let async_arrow = parse(Lang::JavaScript, "items.map(async x => x);\n");
        assert!(
            colliding_bytes(&async_arrow).is_empty(),
            "async starts before the parameter, {:?}",
            dump_symbols(&async_arrow)
        );
        let anon = parse(Lang::JavaScript, "describe('x', function () {});\n");
        assert_eq!(
            named(&anon, "_").len(),
            1,
            "the function keyword is not a second closure, {:?}",
            dump_symbols(&anon)
        );
        assert!(
            colliding_bytes(&anon).is_empty(),
            "{:?}",
            dump_symbols(&anon)
        );
    }

    fn dump_symbols(file: &crate::model::PackedFile) -> Vec<String> {
        file.symbols
            .iter()
            .enumerate()
            .map(|(index, symbol)| {
                format!(
                    "{} {} {} @b{} parent={}",
                    crate::model::kind_name(symbol.kind),
                    crate::model::role_name(symbol.role),
                    file.strings[symbol.name as usize],
                    symbol.name_byte,
                    address(file, u32::try_from(index).unwrap_or(crate::model::NONE))
                )
            })
            .collect()
    }

    #[test]
    fn syntax_spans_nest_and_scopes_overlap() {
        let src = "fn outer() {\n    let name = 1;\n    fn inner() {}\n    let later = name;\n}\n";
        let file = parse(Lang::Rust, src);
        let inner = named(&file, "inner")
            .into_iter()
            .find(|symbol| symbol.kind == KIND_FN)
            .expect("inner");
        let byte = inner.span_end;
        let linear = innermost_linear(&file.symbols, byte).expect("syntax");
        let indexed = innermost(&file, byte).expect("syntax walk");
        assert_eq!(linear, indexed, "{:?}", dump_symbols(&file));
        assert_eq!(file.symbols[indexed as usize].kind, KIND_FN);
        let scopes = scope_span_order(&file);
        let walked = innermost_scope(&file, &scopes, byte);
        let tight = tightest_scope(&file, byte).expect("scope");
        assert_eq!(file.symbols[tight as usize].kind, KIND_VAR);
        assert_ne!(walked, Some(tight), "{:?}", dump_symbols(&file));
        let use_of_name = file
            .sites
            .iter()
            .find(|site| {
                site.ref_kind == crate::model::REF_READ
                    && file.strings[site.name as usize] == "name"
            })
            .expect("read");
        let target = resolve_name(&file, use_of_name.name, use_of_name.start).expect("local");
        assert_eq!(file.symbols[target as usize].kind, KIND_VAR);
        assert_eq!(
            file.strings[file.symbols[target as usize].name as usize],
            "name"
        );
    }

    #[test]
    fn javascript_class_method_and_nested_function() {
        let src = "class Greeter {\n  hello(name) {\n    const value = name;\n    return value;\n  }\n}\nfunction outer() {\n  function inner() {}\n}\n";
        let file = parse(Lang::JavaScript, src);
        let hello = named(&file, "hello").into_iter().next().expect("hello");
        let parent = &file.symbols[hello.parent as usize];
        assert_eq!(file.strings[parent.name as usize], "Greeter");
        let inner = named(&file, "inner").into_iter().next().expect("inner");
        let inner_parent = &file.symbols[inner.parent as usize];
        assert_eq!(file.strings[inner_parent.name as usize], "outer");
        assert!(
            named(&file, "value")
                .iter()
                .any(|symbol| symbol.kind == KIND_VAR)
        );
    }

    #[test]
    fn java_overloads_share_a_parent_and_differ_by_byte() {
        let src = "class Box {\n  int get(int i) { return i; }\n  int get(int i, int j) { return i; }\n}\n";
        let file = parse(Lang::Java, src);
        let gets: Vec<_> = named(&file, "get")
            .into_iter()
            .filter(|symbol| symbol.kind == KIND_FN)
            .collect();
        assert_eq!(
            gets.len(),
            2,
            "symbols: {:?}",
            file.symbols
                .iter()
                .map(|s| &file.strings[s.name as usize])
                .collect::<Vec<_>>()
        );
        assert_eq!(gets[0].parent, gets[1].parent);
        assert_ne!(gets[0].name_byte, gets[1].name_byte);
    }

    #[test]
    fn go_methods_attach_to_the_receiver_type() {
        let src =
            "type Server struct{}\nfunc (s *Server) Listen() {}\nfunc (c *Client) Close() {}\n";
        let file = parse(Lang::Go, src);
        let listen = named(&file, "Listen").into_iter().next().expect("Listen");
        let parent = &file.symbols[listen.parent as usize];
        assert_eq!(file.strings[parent.name as usize], "Server");
        let close = named(&file, "Close").into_iter().next().expect("Close");
        let close_parent = &file.symbols[close.parent as usize];
        assert_eq!(file.strings[close_parent.name as usize], "Client");
    }

    #[test]
    fn c_function_struct_and_parameter() {
        let src = "struct Greeter { int name; };\nint hello(int name) { return name; }\n";
        let file = parse(Lang::C, src);
        assert!(
            named(&file, "Greeter")
                .iter()
                .any(|symbol| symbol.kind == crate::model::KIND_STRUCT)
        );
        assert!(
            named(&file, "hello")
                .iter()
                .any(|symbol| symbol.kind == KIND_FN)
        );
        assert!(
            named(&file, "name")
                .iter()
                .any(|symbol| symbol.kind == crate::model::KIND_FIELD || symbol.kind == KIND_VAR)
        );
    }
}
