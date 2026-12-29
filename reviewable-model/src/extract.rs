//! Walk a Tree-sitter tree into the packed file model.
//!
//! Language rules live in [`crate::language`]. This walk records the symbols
//! and references a language module describes. It does not match on a language
//! name.

use std::collections::HashMap;
use std::collections::HashSet;

use tree_sitter::Node;
use tree_sitter::Parser;

use crate::language::Binding;
use crate::language::Container;
use crate::language::Declarator;
use crate::language::Definition;
use crate::language::Language;
use crate::language::NameUse;
use crate::language::Parent;
use crate::language::Scope;
use crate::language::SymbolName;
use crate::language::collapse;
use crate::language::first_type_ident;
use crate::model::CALL_METHOD;
use crate::model::CALL_SCOPED;
use crate::model::KIND_CLASS;
use crate::model::KIND_CONST;
use crate::model::KIND_ENUM;
use crate::model::KIND_FIELD;
use crate::model::KIND_FN;
use crate::model::KIND_IFACE;
use crate::model::KIND_IMPL;
use crate::model::KIND_STRUCT;
use crate::model::KIND_TRAIT;
use crate::model::KIND_TYPE;
use crate::model::KIND_VAR;
use crate::model::NONE;
use crate::model::PackedFile;
use crate::model::PackedSite;
use crate::model::PackedSym;
use crate::model::REF_CALL;
use crate::model::REF_IMPORT;
use crate::model::REF_READ;
use crate::model::REF_TYPE;
use crate::model::REF_VALUE;
use crate::model::REF_WRITE;
use crate::model::ROLE_ITEM;
use crate::model::ROLE_LOCAL;
use crate::model::ROLE_METHOD;
use crate::model::ROLE_NESTED;
use crate::model::ROLE_PARAM;
use crate::model::ROLE_RECEIVER;
use crate::model::ROLE_STATIC;
use crate::model::ROLE_VARIANT;
use crate::model::finish;
use crate::model::idx;
use crate::model::is_container;

const MAX_SYMBOLS: usize = 100_000;
const MAX_SITES: usize = 400_000;

/// Raw symbols, sites, and diagnostics extracted from one parsed file.
#[derive(Debug)]
pub struct Extracted {
    /// Indexed per-file model prior to [`crate::model::publish`].
    pub file: PackedFile,
    /// Counts of interesting syntax node kinds not handled by the language module.
    pub unhandled: HashMap<String, u32>,
    /// Whether extraction stopped early upon reaching symbol or site limits.
    pub truncated: bool,
}

struct PendingRecv {
    method: u32,
    name: u32,
    name_byte: u32,
    name_end: u32,
}

struct Ctx<'a> {
    lang: &'a dyn Language,
    src: &'a str,
    pool: HashMap<String, u32>,
    strings: Vec<String>,
    symbols: Vec<PackedSym>,
    sites: Vec<PackedSite>,
    function_docs: Vec<(u32, u32, u32)>,
    field_spans: Vec<(u32, u32)>,
    method_spans: Vec<(u32, u32)>,
    excluded_scopes: Vec<(u32, u32)>,
    def_bytes: HashSet<u32>,
    field_aliases: HashSet<(u32, u32)>,
    container: u32,
    scope_end: u32,
    stack: Vec<u8>,
    unhandled: HashMap<String, u32>,
    truncated: bool,
    reuse_fn_at: Option<u32>,
    pending_recv: Vec<PendingRecv>,
    value_paths: Vec<ValueUse>,
    macro_parser: Option<Parser>,
    macro_depth: usize,
}

struct ValueUse {
    site: u32,
    qualifiers: Vec<u32>,
}

/// Parses `src` with `parser` and extracts symbols and references using `lang`.
pub fn extract_with(parser: &mut Parser, lang: &dyn Language, src: &str) -> Option<Extracted> {
    let tree = parser.parse(src, None)?;
    Some(extract_tree(&tree, lang, src))
}

/// Extract from a tree parsed with this grammar and the exact same source bytes.
pub fn extract_tree(tree: &tree_sitter::Tree, lang: &dyn Language, src: &str) -> Extracted {
    let mut ctx = Ctx {
        lang,
        src,
        pool: HashMap::new(),
        strings: Vec::new(),
        symbols: Vec::new(),
        sites: Vec::new(),
        function_docs: Vec::new(),
        field_spans: Vec::new(),
        method_spans: Vec::new(),
        excluded_scopes: Vec::new(),
        def_bytes: HashSet::new(),
        field_aliases: HashSet::new(),
        container: NONE,
        scope_end: u32::try_from(src.len()).unwrap_or(u32::MAX),
        stack: Vec::new(),
        unhandled: HashMap::new(),
        truncated: false,
        reuse_fn_at: None,
        pending_recv: Vec::new(),
        value_paths: Vec::new(),
        macro_parser: None,
        macro_depth: 0,
    };
    walk(tree.root_node(), &mut ctx);
    link_receivers(&mut ctx);
    resolve_value_paths(&mut ctx);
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
    let mut file = finish(strings, symbols, sites, src, field_spans, method_spans);
    file.identifier_spans = identifier_spans(tree.root_node(), lang);
    ctx.function_docs.sort_unstable();
    file.function_docs = ctx.function_docs;
    file.excluded_scopes = ctx.excluded_scopes;
    lang.refine_sites(&mut file, tree.root_node(), src);
    Extracted {
        file,
        unhandled,
        truncated,
    }
}

/// The symbol walk skips some syntax, such as a type annotation beside an
/// arrow function. Visit the original tree in source order so navigation
/// includes those names and never depends on a synthetic macro expansion.
fn identifier_spans(root: Node<'_>, lang: &dyn Language) -> Vec<(u32, u32)> {
    let mut spans = Vec::new();
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        let kind = node.kind();
        if lang.is_ident(kind) || matches!(kind, "crate" | "super" | "self") {
            if !node.is_missing() {
                spans.push((start_byte(node), end_byte(node)));
            }
        } else if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return spans;
            }
        }
    }
}

fn resolve_value_paths(ctx: &mut Ctx<'_>) {
    let pending: Vec<(u32, Vec<u32>)> = ctx
        .value_paths
        .iter()
        .map(|value| (value.site, value.qualifiers.clone()))
        .collect();
    for (site_index, qualifiers) in pending {
        let Some(site) = ctx.sites.get(idx(site_index)) else {
            continue;
        };
        let name = site.name;
        let byte = site.start;
        let target = crate::model::resolve_qualified_fn(&ctx.symbols, &qualifiers, name, byte);
        if let Some(site) = ctx.sites.get_mut(idx(site_index)) {
            site.pad[0] = 1;
            if let Some(target) = target {
                site.target = target;
            }
        }
    }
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
        if let Some(method) = ctx.symbols.get_mut(idx(item.method)) {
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
    if ctx.truncated || node.is_missing() {
        return;
    }
    if node.is_error() {
        if ctx.lang.recover_definitions(node) {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if !child.has_error()
                    && matches!(child.kind(), "namespace_definition" | "function_definition")
                {
                    walk(child, ctx);
                }
            }
        }
        return;
    }
    if ctx.symbols.len() >= MAX_SYMBOLS || ctx.sites.len() >= MAX_SITES {
        ctx.truncated = true;
        return;
    }
    let kind = node.kind();
    let lang = ctx.lang;
    // Bound repeated parsing of deeply nested macro arguments.
    if kind == "token_tree"
        && ctx.macro_depth < 16
        && let Some((args, resume)) = lang.macro_expressions(node, ctx.src)
        && let Some(mut tree) = parse_arguments(ctx, &args)
    {
        // Shift the tree itself so parent() also sees original file offsets.
        // root_node_with_offset only shifts downward traversal.
        tree.edit(&tree_sitter::InputEdit {
            start_byte: 0,
            old_end_byte: 0,
            new_end_byte: node.start_byte(),
            start_position: tree_sitter::Point::default(),
            old_end_position: tree_sitter::Point::default(),
            new_end_position: node.start_position(),
        });
        let root = tree.root_node();
        ctx.macro_depth += 1;
        walk_children(root, ctx);
        ctx.macro_depth -= 1;
        for index in resume..node.child_count() {
            if let Some(child) = node.child(index) {
                walk(child, ctx);
            }
        }
        return;
    }
    if lang.is_block(kind) {
        let saved = ctx.scope_end;
        ctx.scope_end = end_byte(node);
        walk_children(node, ctx);
        ctx.scope_end = saved;
        return;
    }
    if let Some(at) = ctx.reuse_fn_at
        && at == start_byte(node)
        && lang.is_fn_value(kind)
    {
        ctx.reuse_fn_at = None;
        emit_sole_parameter(node, ctx);
        walk_children(node, ctx);
        return;
    }
    if node.is_named() {
        let defined = {
            let scope = scope_of(ctx);
            lang.define(node, &scope)
        };
        if let Some(defined) = defined
            && apply_definition(node, ctx, defined)
        {
            return;
        }
    }
    if lang.is_ident(kind) {
        record_occurrence(node, ctx);
        maybe_ref(node, ctx);
        return;
    }
    if interesting(kind) {
        *ctx.unhandled.entry(kind.to_owned()).or_default() += 1;
    }
    walk_children(node, ctx);
}

fn parse_arguments(ctx: &mut Ctx<'_>, args: &str) -> Option<tree_sitter::Tree> {
    if ctx.macro_parser.is_none() {
        let mut parser = Parser::new();
        parser.set_language(&ctx.lang.grammar()).ok()?;
        ctx.macro_parser = Some(parser);
    }
    let tree = ctx.macro_parser.as_mut()?.parse(args, None)?;
    (!tree.root_node().has_error()).then_some(tree)
}

fn scope_of<'a>(ctx: &'a Ctx<'_>) -> Scope<'a> {
    Scope {
        src: ctx.src,
        stack: &ctx.stack,
        container: ctx.container,
        container_kind: ctx
            .symbols
            .get(idx(ctx.container))
            .map(|symbol| symbol.kind),
        scope_end: ctx.scope_end,
        symbols: &ctx.symbols,
        strings: &ctx.strings,
    }
}

fn walk_children(node: Node<'_>, ctx: &mut Ctx<'_>) {
    let count = node.child_count();
    for index in 0..count {
        if let Some(child) = node.child(index) {
            walk(child, ctx);
        }
    }
}

fn apply_definition(node: Node<'_>, ctx: &mut Ctx<'_>, defined: Definition<'_>) -> bool {
    match defined {
        Definition::Container(spec) => apply_container(node, ctx, spec),
        Definition::Binding(spec) => apply_binding(node, ctx, spec),
    }
}

fn apply_container(node: Node<'_>, ctx: &mut Ctx<'_>, spec: Container<'_>) -> bool {
    if spec.needs_body && node.child_by_field_name("body").is_none() && !spec.allow_nobody {
        return false;
    }
    let role = fn_role(ctx, spec.kind, spec.role);
    let (name_id, name_node, name_end) = placed_name(ctx, node, spec.name);
    let name_byte = name_node.map_or_else(|| start_byte(node), start_byte);
    let (parent, receiver) = match spec.parent {
        Parent::Enclosing => (ctx.container, None),
        Parent::Receiver(ident) => (NONE, ident.and_then(|ident| receiver_link(ctx, ident))),
    };
    emit_container(
        node, ctx, spec.kind, role, name_id, name_node, name_byte, name_end, parent, receiver,
    );
    true
}

fn receiver_link(ctx: &mut Ctx<'_>, ident: Node<'_>) -> Option<(u32, u32, u32)> {
    let text = node_text(ident, ctx.src)?.to_owned();
    let id = intern(ctx, &text);
    Some((id, start_byte(ident), end_byte(ident)))
}

fn placed_name<'a>(
    ctx: &mut Ctx<'_>,
    node: Node<'a>,
    spec_name: SymbolName<'a>,
) -> (u32, Option<Node<'a>>, u32) {
    match spec_name {
        SymbolName::Unnamed => {
            let id = intern(ctx, "_");
            (id, None, start_byte(node))
        }
        SymbolName::Label { text, at } => {
            let id = intern(ctx, &text);
            (id, Some(at), end_byte(at))
        }
        SymbolName::Node(name_at) => {
            let lang = ctx.lang;
            if !lang.is_ident(name_at.kind()) && first_type_ident(name_at).is_none() {
                let text = collapse(node_text(name_at, ctx.src).unwrap_or("_"));
                let id = intern(ctx, &text);
                (id, Some(name_at), end_byte(name_at))
            } else {
                let leaf = if lang.is_ident(name_at.kind()) {
                    name_at
                } else {
                    first_type_ident(name_at).unwrap_or(name_at)
                };
                let text = node_text(leaf, ctx.src).unwrap_or("_").to_owned();
                let id = intern(ctx, &text);
                (id, Some(leaf), end_byte(leaf))
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "mirrors the columns of one symbol row"
)]
fn emit_container(
    node: Node<'_>,
    ctx: &mut Ctx<'_>,
    kind: u8,
    role: u8,
    name: u32,
    name_node: Option<Node<'_>>,
    name_byte: u32,
    _name_end: u32,
    parent: u32,
    receiver: Option<(u32, u32, u32)>,
) {
    let span_start = start_byte(node);
    let span_end = end_byte(node);
    if kind == KIND_FN && name_node.is_some() {
        for doc in ctx.lang.function_docs(node) {
            ctx.function_docs
                .push((start_byte(doc), end_byte(doc), span_start));
        }
    }
    let sig_end = node
        .child_by_field_name("body")
        .map_or(span_end, start_byte);
    let id = push_symbol(
        ctx, kind, role, name, parent, name_byte, span_start, span_end, sig_end,
    );
    if let Some((recv_name, recv_byte, recv_end)) = receiver {
        ctx.pending_recv.push(PendingRecv {
            method: id,
            name: recv_name,
            name_byte: recv_byte,
            name_end: recv_end,
        });
    }
    if let Some(name_node) = name_node {
        ctx.def_bytes.insert(start_byte(name_node));
    } else {
        ctx.def_bytes.insert(name_byte);
    }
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
    emit_sole_parameter(node, ctx);
    if let Some(name_node) = name_node {
        walk_children_except(node, ctx, start_byte(name_node));
    } else {
        walk_children(node, ctx);
    }
    ctx.stack.pop();
    ctx.container = saved_container;
    ctx.scope_end = saved_end;
}

fn apply_binding(node: Node<'_>, ctx: &mut Ctx<'_>, binding: Binding<'_>) -> bool {
    match binding {
        Binding::Field { name, parent } | Binding::FieldAlias { name, parent } => {
            let alias = matches!(binding, Binding::FieldAlias { .. });
            let key = intern(ctx, node_text(name, ctx.src).unwrap_or("_"));
            let reuse = if alias {
                ctx.field_aliases.insert((parent, key));
                ctx.symbols
                    .iter()
                    .any(|s| s.kind == KIND_FIELD && s.parent == parent && s.name == key)
            } else {
                ctx.field_aliases.contains(&(parent, key))
            };
            if reuse {
                // Attribute stores already get a field span from name_use.
                if ctx.lang.name_use(name).is_none() {
                    ctx.field_spans.push((start_byte(name), end_byte(name)));
                }
            } else {
                emit_named_field(ctx, name, parent);
            }
            walk_children(node, ctx);
            true
        }
        Binding::Guard { names, failure } => {
            let Ok(exclusion) = u16::try_from(ctx.excluded_scopes.len() + 1) else {
                ctx.truncated = true;
                return true;
            };
            ctx.excluded_scopes.push((failure.start, failure.end));
            for (name, visible) in names {
                let next = ctx.symbols.len();
                emit_binding(
                    ctx,
                    name,
                    KIND_VAR,
                    ROLE_LOCAL,
                    ctx.scope_end,
                    Some(end_byte(name)..visible),
                );
                if let Some(symbol) = ctx.symbols.get_mut(next) {
                    symbol.exclusion = exclusion;
                }
            }
            walk_children(node, ctx);
            true
        }
        Binding::Pattern { names, scope } => {
            for (name, declaration_end) in names {
                emit_binding(
                    ctx,
                    name,
                    KIND_VAR,
                    ROLE_LOCAL,
                    scope.end,
                    Some(declaration_end..scope.start),
                );
            }
            walk_children(node, ctx);
            true
        }
        Binding::Names {
            kind,
            role,
            names,
            scope_is_node,
        } => {
            if names.is_empty() {
                return false;
            }
            let span_end = if scope_is_node {
                end_byte(node)
            } else {
                ctx.scope_end.max(end_byte(node))
            };
            for name_node in names {
                emit_binding(ctx, name_node, kind, role, span_end, None);
            }
            walk_children(node, ctx);
            true
        }
        Binding::Declarators { kind, role, items } => {
            if items.is_empty() {
                return false;
            }
            let mut saw = false;
            for item in items {
                match item {
                    Declarator::Names {
                        node,
                        names,
                        scope_end,
                    } => {
                        for name_node in names {
                            emit_binding(ctx, name_node, kind, role, scope_end, None);
                            saw = true;
                        }
                        walk_children(node, ctx);
                    }
                    Declarator::Function { name, value } => {
                        saw = emit_function_value(ctx, name, value) || saw;
                    }
                }
            }
            saw
        }
    }
}

fn emit_function_value(ctx: &mut Ctx<'_>, leaf: Node<'_>, value: Node<'_>) -> bool {
    let text = node_text(leaf, ctx.src).unwrap_or("_").to_owned();
    let name = intern(ctx, &text);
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
        start_byte(value),
        end_byte(value),
        start_byte(value),
    );
    ctx.def_bytes.insert(start_byte(leaf));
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
    true
}

fn emit_sole_parameter(node: Node<'_>, ctx: &mut Ctx<'_>) {
    let Some(param) = ctx.lang.sole_parameter(node) else {
        return;
    };
    emit_binding(ctx, param, KIND_VAR, ROLE_PARAM, ctx.scope_end, None);
}

fn emit_binding(
    ctx: &mut Ctx<'_>,
    name_node: Node<'_>,
    sym_kind: u8,
    role: u8,
    scope_end: u32,
    initializer: Option<std::ops::Range<u32>>,
) {
    if !ctx.lang.is_ident(name_node.kind()) {
        return;
    }
    let text = node_text(name_node, ctx.src).unwrap_or("_");
    if text == "_" || ctx.lang.ignored_binding(text) {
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
    if let Some(symbol) = ctx.symbols.get_mut(idx(id)) {
        if let Some(gap) = initializer {
            // All alternatives declare the same names. Cover the remaining
            // pattern so repeated declarations resolve to the first one.
            symbol.span_end = gap.start;
            symbol.scope_start = gap.end;
        }
        symbol.scope_end = scope_end.max(symbol.span_end);
    }
    ctx.def_bytes.insert(start_byte(name_node));
}

fn walk_children_except(node: Node<'_>, ctx: &mut Ctx<'_>, skip_start: u32) {
    let count = node.child_count();
    for index in 0..count {
        if let Some(child) = node.child(index) {
            // Skip the name leaf. A wider node that merely starts there is still walked.
            if start_byte(child) == skip_start
                && end_byte(child) <= skip_start.saturating_add(512)
                && ctx.lang.is_ident(child.kind())
            {
                continue;
            }
            walk(child, ctx);
        }
    }
}

fn maybe_ref(node: Node<'_>, ctx: &mut Ctx<'_>) {
    let start = start_byte(node);
    if ctx.def_bytes.contains(&start) {
        return;
    }
    let Some(text) = node_text(node, ctx.src) else {
        return;
    };
    if text.is_empty() || text == "_" {
        return;
    }
    let name = intern(ctx, text);
    if let Some(usage @ (NameUse::Label | NameUse::QualifiedType | NameUse::Annotation)) =
        ctx.lang.name_use(node)
    {
        let mut site = PackedSite {
            origin: ctx.container,
            name,
            ref_kind: if matches!(usage, NameUse::Label) {
                crate::model::REF_LABEL
            } else {
                REF_TYPE
            },
            form: 0,
            pad: [0; 2],
            start,
            end: end_byte(node),
            target: NONE,
            qualifier: NONE,
        };
        if !matches!(usage, NameUse::Annotation) {
            site.constrain(NONE);
        }
        ctx.sites.push(site);
        return;
    }
    // A direct call keeps the symbol-identity form. A function passed into a
    // call is not that call: it is a value use, resolved to one address later.
    if direct_call(ctx.lang, node, ctx.src).is_none()
        && let Some(path) = ctx.lang.function_value(node)
    {
        let site_index = u32::try_from(ctx.sites.len()).unwrap_or(NONE);
        let qualified = !path.is_empty();
        ctx.sites.push(PackedSite {
            origin: ctx.container,
            name,
            ref_kind: REF_VALUE,
            form: if qualified {
                CALL_SCOPED
            } else {
                crate::model::CALL_BARE
            },
            pad: [0; 2],
            start,
            end: end_byte(node),
            target: NONE,
            qualifier: NONE,
        });
        if qualified {
            let mut qualifiers = Vec::with_capacity(path.len());
            let mut complete = true;
            for qualifier in &path {
                if let Some(text) = node_text(*qualifier, ctx.src) {
                    qualifiers.push(intern(ctx, text));
                } else {
                    complete = false;
                }
            }
            if complete {
                ctx.value_paths.push(ValueUse {
                    site: site_index,
                    qualifiers,
                });
            }
        }
        return;
    }
    let (ref_kind, form, qualifier) = if ctx.lang.is_implicit_call(node, text) {
        (
            crate::model::REF_IMPLICIT_CALL,
            crate::model::CALL_BARE,
            None,
        )
    } else {
        classify_ref(ctx.lang, node, ctx.src)
    };
    let qualifier = qualifier.map_or(NONE, |text| intern(ctx, &text));
    ctx.sites.push(PackedSite {
        origin: ctx.container,
        name,
        ref_kind,
        form,
        pad: [0; 2],
        start,
        end: end_byte(node),
        target: NONE,
        qualifier,
    });
}

fn classify_ref(lang: &dyn Language, node: Node<'_>, src: &str) -> (u8, u8, Option<String>) {
    if let Some(call) = direct_call(lang, node, src) {
        return (REF_CALL, call.form, call.qualifier);
    }
    if lang.is_type_ident(node.kind()) {
        return (REF_TYPE, 0, None);
    }
    if has_import_ancestor(lang, node) {
        return (REF_IMPORT, 0, None);
    }
    if is_write_target(lang, node) {
        return (REF_WRITE, 0, None);
    }
    (REF_READ, 0, None)
}

struct DirectCall {
    form: u8,
    qualifier: Option<String>,
}

/// A direct call of this identifier. A computed or subscript callee is not one:
/// the name inside it is a value, and it must not bind to a function.
fn direct_call(lang: &dyn Language, node: Node<'_>, src: &str) -> Option<DirectCall> {
    if inside_dynamic(node) {
        return None;
    }
    let mut cursor = node;
    let mut form = crate::model::CALL_BARE;
    let mut qualifier = None;
    for _ in 0..8 {
        let parent = cursor.parent()?;
        if lang.is_call_node(parent.kind()) {
            if !call_names_this(lang, parent, node) {
                return None;
            }
            if let Some(object) = match parent.kind() {
                "method_invocation" => parent.child_by_field_name("object"),
                "call" => parent.child_by_field_name("receiver"),
                _ => None,
            } {
                if dynamic_expr(object) {
                    return None;
                }
                return Some(DirectCall {
                    form: CALL_METHOD,
                    qualifier: simple_name(object, src),
                });
            }
            return Some(DirectCall { form, qualifier });
        }
        // A Rust turbofish wraps the callee. Only the function child can
        // carry the call, and the wrapper leaves its receiver/path intact.
        if parent.kind() == "generic_function"
            && parent.child_by_field_name("function") == Some(cursor)
        {
            cursor = parent;
            continue;
        }
        if let Some(path_form) = path_form(parent.kind()) {
            if dynamic_expr(parent) {
                return None;
            }
            form = path_form;
            if qualifier.is_none() {
                qualifier = qualifier_text(parent, src);
            }
            cursor = parent;
            continue;
        }
        return None;
    }
    None
}

fn path_form(kind: &str) -> Option<u8> {
    match kind {
        "field_expression"
        | "attribute"
        | "member_expression"
        | "selector_expression"
        | "navigation_expression"
        | "navigation_suffix"
        | "member_access_expression"
        | "member_binding_expression"
        | "field_access" => Some(CALL_METHOD),
        "scoped_identifier" | "qualified_identifier" | "scoped_type_identifier" => {
            Some(CALL_SCOPED)
        }
        _ => None,
    }
}

fn qualifier_text(parent: Node<'_>, src: &str) -> Option<String> {
    if matches!(
        parent.kind(),
        "scoped_identifier" | "qualified_identifier" | "scoped_type_identifier"
    ) {
        let path = parent
            .child_by_field_name("path")
            .or_else(|| parent.child_by_field_name("scope"))?;
        return node_text(path, src).map(collapse);
    }
    let receiver = parent
        .child_by_field_name("object")
        .or_else(|| parent.child_by_field_name("value"))
        .or_else(|| parent.child_by_field_name("operand"))
        .or_else(|| parent.child_by_field_name("argument"))
        .or_else(|| parent.child_by_field_name("target"))
        .or_else(|| match parent.kind() {
            "member_access_expression" => parent.child_by_field_name("expression"),
            "member_binding_expression" => {
                let access = parent.parent()?.parent()?;
                if access.kind() != "conditional_access_expression" {
                    return None;
                }
                access.child_by_field_name("condition")
            }
            "navigation_expression" => parent.named_child(0).filter(|n| n.kind() == "identifier"),
            _ => None,
        })?;
    simple_name(receiver, src)
}

fn simple_name(node: Node<'_>, src: &str) -> Option<String> {
    let text = node_text(node, src)?;
    if matches!(
        node.kind(),
        "identifier"
            | "type_identifier"
            | "field_identifier"
            | "property_identifier"
            | "this"
            | "super"
            | "self"
            | "simple_identifier"
            | "self_expression"
            | "super_expression"
    ) {
        Some(text.to_owned())
    } else {
        None
    }
}

fn inside_dynamic(node: Node<'_>) -> bool {
    let mut cursor = node;
    for _ in 0..8 {
        let Some(parent) = cursor.parent() else {
            return false;
        };
        if dynamic_expr(parent) {
            return true;
        }
        if matches!(
            parent.kind(),
            "call_expression" | "call" | "method_invocation" | "macro_invocation"
        ) {
            return false;
        }
        cursor = parent;
    }
    false
}

fn dynamic_expr(node: Node<'_>) -> bool {
    match node.kind() {
        "subscript"
        | "index_expression"
        | "subscript_expression"
        | "array_access"
        | "slice_expression" => true,
        "member_expression" => (0..node.child_count()).any(|index| {
            node.child(index)
                .is_some_and(|child| !child.is_named() && child.kind() == "[")
        }),
        _ => false,
    }
}

fn call_names_this(lang: &dyn Language, parent: Node<'_>, node: Node<'_>) -> bool {
    let Some(callee) = lang.call_callee(parent) else {
        return false;
    };
    callee.start_byte() <= node.start_byte()
        && node.end_byte() <= callee.end_byte()
        && trailing_ident_end(lang, callee) == end_byte(node)
}

fn trailing_ident_end(lang: &dyn Language, node: Node<'_>) -> u32 {
    if lang.is_ident(node.kind()) {
        return end_byte(node);
    }
    if let Some(field) = node
        .child_by_field_name("field")
        .or_else(|| node.child_by_field_name("name"))
        .or_else(|| node.child_by_field_name("attribute"))
        .or_else(|| node.child_by_field_name("property"))
    {
        return trailing_ident_end(lang, field);
    }
    let mut last = end_byte(node);
    let count = node.named_child_count();
    for index in 0..count {
        if let Some(child) = node.named_child(u32::try_from(index).unwrap_or(0))
            && (lang.is_ident(child.kind()) || lang.is_path_node(child.kind()))
        {
            last = trailing_ident_end(lang, child);
        }
    }
    last
}

fn has_import_ancestor(lang: &dyn Language, node: Node<'_>) -> bool {
    let mut cursor = node;
    for _ in 0..12 {
        let Some(parent) = cursor.parent() else {
            return false;
        };
        if lang.is_import_node(parent.kind()) {
            return true;
        }
        if lang.stops_import_search(parent.kind()) {
            return false;
        }
        cursor = parent;
    }
    false
}

/// A name being stored into.
///
/// `local = 1` writes `local`. `self.field = 1` and `self.field += 1` write
/// `field` and do not write `self`. `Nav { field: 1 }` writes `field`. A
/// pattern `Nav { field: local }` reads `field`. A dereference `*local = 1`
/// reads `local`. Parentheses do not change the place: `(local) = 1` writes
/// `local`, and `(self.field) = 1` writes `field`.
fn is_write_target(lang: &dyn Language, node: Node<'_>) -> bool {
    if lang.is_assignment_target(node) {
        return true;
    }
    if is_struct_field_init(node) || lang.is_binding_write(node) {
        return true;
    }
    let mut cursor = node;
    for _ in 0..8 {
        let Some(parent) = cursor.parent() else {
            return false;
        };
        if lang.is_write_node(parent.kind()) {
            return parent.child_by_field_name("left").is_some_and(|left| {
                left.start_byte() <= node.start_byte() && node.end_byte() <= left.end_byte()
            });
        }
        if assigned_field(parent, cursor)
            || matches!(
                parent.kind(),
                "parenthesized_expression" | "expression_list"
            )
        {
            cursor = parent;
            continue;
        }
        return false;
    }
    false
}

/// The field name of an access, not the receiver. Climbing stops at `self` in
/// `self.field = 1`, so the receiver stays a read.
fn assigned_field(parent: Node<'_>, child: Node<'_>) -> bool {
    if !matches!(
        parent.kind(),
        "field_expression"
            | "attribute"
            | "member_expression"
            | "selector_expression"
            | "navigation_expression"
            | "field_access"
    ) {
        return false;
    }
    ["field", "attribute", "property"]
        .into_iter()
        .any(|field| parent.child_by_field_name(field) == Some(child))
}

/// `Nav { field: 1 }` stores into `field`. A pattern uses a different node.
fn is_struct_field_init(node: Node<'_>) -> bool {
    let Some(init) = node.parent() else {
        return false;
    };
    if init.kind() != "field_initializer" || init.child_by_field_name("field") != Some(node) {
        return false;
    }
    init.parent()
        .and_then(|list| list.parent())
        .is_some_and(|owner| owner.kind() == "struct_expression")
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
    if role == crate::model::ROLE_CLOSURE
        || role == ROLE_METHOD
        || role == crate::model::ROLE_CONSTRUCTOR
    {
        return role;
    }
    if ctx.stack.last().copied() == Some(KIND_FN) {
        return ROLE_NESTED;
    }
    if ctx.stack.iter().rev().any(|kind| {
        matches!(
            *kind,
            KIND_IMPL | KIND_TRAIT | KIND_CLASS | KIND_IFACE | KIND_STRUCT | KIND_ENUM
        )
    }) {
        return ROLE_METHOD;
    }
    ROLE_ITEM
}

fn emit_named_field(ctx: &mut Ctx<'_>, name_node: Node<'_>, parent: u32) {
    let Some(text) = node_text(name_node, ctx.src) else {
        return;
    };
    if text == "_" || ctx.lang.ignored_binding(text) {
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

fn record_occurrence(node: Node<'_>, ctx: &mut Ctx<'_>) {
    let Some(role) = ctx.lang.name_use(node) else {
        return;
    };
    let start = start_byte(node);
    let end = end_byte(node);
    if end <= start {
        return;
    }
    match role {
        NameUse::Label | NameUse::QualifiedType | NameUse::Annotation => {}
        NameUse::Field => ctx.field_spans.push((start, end)),
        NameUse::Method => ctx.method_spans.push((start, end)),
    }
}

fn in_type_scope(ctx: &Ctx<'_>) -> bool {
    ctx.stack.iter().rev().any(|kind| {
        matches!(
            *kind,
            KIND_CLASS | KIND_IFACE | KIND_IMPL | KIND_TRAIT | KIND_ENUM
        )
    }) && ctx.stack.last().copied() != Some(KIND_FN)
}

#[expect(
    clippy::too_many_arguments,
    reason = "mirrors the columns of one symbol row"
)]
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
    let (kind, role) = if kind == KIND_CONST && ctx.stack.last().copied() == Some(KIND_FN) {
        let role = if role == ROLE_STATIC {
            ROLE_STATIC
        } else {
            ROLE_LOCAL
        };
        (KIND_VAR, role)
    } else {
        (kind, role)
    };
    let id = u32::try_from(ctx.symbols.len()).unwrap_or(NONE);
    let span_end = span_end.max(name_byte.saturating_add(1));
    ctx.symbols.push(PackedSym {
        kind,
        role,
        exclusion: 0,
        name,
        parent,
        name_byte,
        span_start,
        span_end,
        scope_start: span_start,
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
    use crate::model::REF_CALL;
    use std::collections::HashMap;
    use std::collections::HashSet;

    use crate::model::NONE;
    use crate::model::REF_READ;
    use crate::model::REF_WRITE;
    use crate::model::ROLE_CLOSURE;
    use crate::model::ROLE_LOCAL;
    use crate::model::ROLE_PARAM;
    use crate::model::address;
    use crate::model::idx;
    use crate::model::innermost;
    use crate::model::innermost_linear;
    use crate::model::innermost_scope;
    use crate::model::line_col;
    use crate::model::resolve_name;
    use crate::model::scope_span_order;
    use crate::model::tightest_scope;
    use tree_sitter::Parser;

    fn parse(id: &str, src: &str) -> crate::model::PackedFile {
        let lang = crate::language::by_id(id).expect("language");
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
            .filter(|symbol| file.strings[idx(symbol.name)] == name)
            .collect()
    }

    fn symbol_id(file: &crate::model::PackedFile, target: &crate::model::PackedSym) -> u32 {
        let pos = file
            .symbols
            .iter()
            .position(|symbol| std::ptr::eq(symbol, target))
            .expect("symbol present");
        u32::try_from(pos).expect("symbol id fits u32")
    }

    // A shadowing declaration must not steal reads in its own initializer.
    // Check both the definition lookup and the published reference targets.
    fn check_shadowed_reads(src: &str, expected: &[usize]) {
        check_scoped_reads("rust", src, expected);
    }

    fn check_scoped_reads(language: &str, src: &str, expected: &[usize]) {
        let file = crate::model::publish(parse(language, src));
        let bindings = named(&file, "item");
        assert_eq!(bindings.len(), 2);
        let name = bindings[0].name;
        let sites: Vec<_> = file.sites.iter().filter(|site| site.name == name).collect();
        assert_eq!(sites.len(), expected.len());
        for (site, &binding) in sites.into_iter().zip(expected) {
            let id = symbol_id(&file, bindings[binding]);
            assert_eq!(resolve_name(&file, name, site.start), Some(id), "{site:?}");
            assert_eq!(site.target, id, "{site:?}");
        }
    }

    #[test]
    fn cpp_range_binding_only_shadows_in_body() {
        check_scoped_reads(
            "cpp",
            "void run(List item) { for(const auto& item : item) { read(item); } read(item); }",
            &[0, 1, 0],
        );
    }

    #[test]
    fn csharp_conditional_invocation_preserves_receiver() {
        let src = "class Box { void Ping() {} void Run() { other?.Ping(); } }";
        let file = crate::model::publish(parse("csharp", src));
        let call = file
            .sites
            .iter()
            .find(|site| file.strings[idx(site.name)] == "Ping")
            .unwrap();
        assert_eq!(call.form, crate::model::CALL_METHOD);
        assert_eq!(file.strings[idx(call.qualifier)], "other");
        assert_eq!(call.target, crate::model::NONE);
    }

    #[test]
    fn csharp_foreach_binding_ends_before_the_next_statement() {
        let src = "class Box { void Run(int[] items) { foreach(int item in items) { Read(item); } Done(); } }";
        let file = crate::model::publish(parse("csharp", src));
        let bindings = named(&file, "item");
        assert_eq!(bindings.len(), 1);
        let name = bindings[0].name;
        let sites: Vec<_> = file.sites.iter().filter(|site| site.name == name).collect();
        assert_eq!(sites.len(), 1);
        let id = symbol_id(&file, bindings[0]);
        assert_eq!(resolve_name(&file, name, sites[0].start), Some(id));
        assert_eq!(sites[0].target, id);
        let after = u32::try_from(src.find("Done").unwrap()).unwrap();
        assert_eq!(resolve_name(&file, name, after), None);
    }

    #[test]
    fn kotlin_for_binding_only_shadows_in_body() {
        check_scoped_reads(
            "kotlin",
            "fun run(item: List<Int>) { for (item in item) { read(item) }; read(item) }",
            &[0, 1, 0],
        );
        check_scoped_reads(
            "kotlin",
            "fun run(item: List<Pair<Int,Int>>) { for ((key, item) in item) read(item); read(item) }",
            &[0, 1, 0],
        );
    }

    #[test]
    fn ruby_block_binding_only_shadows_in_body() {
        check_scoped_reads(
            "ruby",
            "def run(item)\n item.each do |item|\n read(item)\n end\n read(item)\nend",
            &[0, 1, 0],
        );
    }

    #[test]
    fn ruby_field_reassignment_keeps_one_definition() {
        let file = crate::model::publish(parse(
            "ruby",
            "class A; def set(v); @x = v; @x = 2; @x; end; end",
        ));
        let fields = named(&file, "@x");
        assert_eq!(fields.len(), 1);
        let id = symbol_id(&file, fields[0]);
        let accesses: Vec<_> = file
            .sites
            .iter()
            .filter(|s| s.target == id)
            .map(|s| s.ref_kind)
            .collect();
        assert_eq!(accesses, [crate::model::REF_WRITE, crate::model::REF_READ]);
    }

    #[test]
    fn cpp_namespace_error_keeps_complete_definitions_only() {
        let src = "namespace lib { namespace { int foo(int n) { return n; } }
#if FOO
int first() {
#else
int second() {
#endif
}
}";
        let file = parse("cpp", src);
        assert_eq!(named(&file, "foo").len(), 1);
        assert_eq!(named(&file, "n").len(), 1);
        assert_eq!(named(&file, "lib").len(), 0);
    }

    #[test]
    fn rust_let_initializer_reads_the_previous_binding() {
        check_shadowed_reads(
            "fn f(item: Option<u8>) -> Option<u8> { let item = item?; Some(item) }",
            &[0, 1],
        );
    }

    #[test]
    fn rust_let_else_reads_the_previous_binding_until_success() {
        check_shadowed_reads(
            "fn f(item: Option<u8>) { let Some(item) = item else { return failed(item) }; ok(item); }",
            &[0, 0, 1],
        );
    }

    #[test]
    fn rust_for_pattern_only_shadows_in_the_body() {
        check_shadowed_reads(
            "fn f(item: &[u8]) { for item in item { read(item); } after(item); }",
            &[0, 1, 0],
        );
    }

    #[test]
    fn rust_destructuring_does_not_bind_constructors_or_path_segments() {
        let src = "fn f(Pair(a, b): Pair) {
    let Some(c) = a else { return };
    for module::Item(d) in b { apply(|Wrap(e)| e + d + c); }
}";
        let file = parse("rust", src);
        for name in ["Pair", "Some", "module", "Item", "Wrap"] {
            assert!(named(&file, name).is_empty(), "spurious binding for {name}");
        }
        for name in ["a", "b", "c", "d", "e"] {
            assert_eq!(named(&file, name).len(), 1, "missing binding for {name}");
        }
    }

    #[test]
    fn rust_explicit_uppercase_bindings_survive_refutable_patterns() {
        let src = "fn f(item: Option<(u8, u8, Option<u8>)>) {
    let Some((mut X, ref Y, Z @ None)) = item else { return };
    X += 1;
    read(Y, Z);
}";
        let file = crate::model::publish(parse("rust", src));
        for name in ["X", "Y", "Z"] {
            let bindings = named(&file, name);
            assert_eq!(bindings.len(), 1, "{name}");
            let site = file
                .sites
                .iter()
                .find(|s| s.name == bindings[0].name)
                .unwrap();
            assert_eq!(site.target, symbol_id(&file, bindings[0]));
        }
        assert!(
            named(&file, "None").is_empty(),
            "None is the matched variant"
        );
    }

    #[test]
    fn rust_multiline_pattern_keeps_the_binding_span_on_its_name() {
        let src = "fn f(item: (u8, u8)) {
    let (first,
         second) = item;
}";
        let file = parse("rust", src);
        for name in ["first", "second"] {
            let symbol = named(&file, name)[0];
            assert_eq!(&src[idx(symbol.span_start)..idx(symbol.span_end)], name);
        }
    }

    #[test]
    fn rust_let_pattern_does_not_capture_a_later_qualifier() {
        let src = "fn f(pair: (u8, u8)) {
    let (name, name::ITEM) = pair else { return };
    read(name);
}";
        let file = crate::model::publish(parse("rust", src));
        let binding = named(&file, "name")[0];
        let id = symbol_id(&file, binding);
        let reads: Vec<_> = file
            .sites
            .iter()
            .filter(|s| s.target == id)
            .map(|s| idx(s.start))
            .collect();
        assert_eq!(reads, [src.rfind("name").unwrap()]);
    }

    #[test]
    fn rust_conditional_bindings_shadow_only_after_success() {
        let src = "fn run(pair: Option<u8>) {
    if let Some(pair) = pair && check(pair) {
        use_it(pair);
    } else { fallback(pair); }
    while let Some(Item { value: pair, flag }) = next(pair) {
        consume(pair, flag);
    }
    after(pair);
}";
        let file = parse("rust", src);
        let pairs = named(&file, "pair");
        assert_eq!(pairs.len(), 3);
        assert_eq!(named(&file, "flag").len(), 1);
        for (site, binding) in [
            ("= ", 0),
            ("check(", 1),
            ("use_it(", 1),
            ("fallback(", 0),
            ("next(", 0),
            ("consume(", 2),
            ("after(", 0),
        ] {
            let byte = u32::try_from(src.find(site).unwrap() + site.len()).unwrap();
            assert_eq!(
                resolve_name(&file, pairs[0].name, byte),
                Some(symbol_id(&file, pairs[binding])),
                "{site}"
            );
        }
    }

    #[test]
    fn rust_conditional_alternatives_share_a_binding_but_exclude_the_initializer() {
        let src = "fn run(pair: Result<u8, u8>) {
    if let Ok(pair) | Err(pair) = pair { consume(pair); }
}";
        let file = parse("rust", src);
        let pairs = named(&file, "pair");
        assert_eq!(pairs.len(), 2);
        for (site, binding) in [("Ok(", 1), ("Err(", 1), ("= ", 0), ("consume(", 1)] {
            let byte = u32::try_from(src.find(site).unwrap() + site.len()).unwrap();
            assert_eq!(
                resolve_name(&file, pairs[0].name, byte),
                Some(symbol_id(&file, pairs[binding])),
                "{site}"
            );
        }
    }

    #[test]
    fn rust_conditional_guard_binding_stays_in_its_arm() {
        let src = "fn run(input: Option<u8>) {
    match input {
        Some(x) if let Some(pair) = lookup(x) && check(pair) => consume(pair),
        _ => (),
    }
}";
        let file = parse("rust", src);
        let pairs = named(&file, "pair");
        assert_eq!(pairs.len(), 1);
        let pair = pairs[0];
        for site in ["check(", "consume("] {
            let byte = u32::try_from(src.find(site).unwrap() + site.len()).unwrap();
            assert_eq!(
                resolve_name(&file, pair.name, byte),
                Some(symbol_id(&file, pair))
            );
        }
        for site in ["lookup(", "_ =>"] {
            let byte = u32::try_from(src.find(site).unwrap()).unwrap();
            assert_eq!(resolve_name(&file, pair.name, byte), None);
        }
    }

    #[test]
    fn rust_match_arm_bindings_resolve_only_in_their_guard_and_body() {
        let src = "fn draw(input: MinimapInput, layout: u8) {
    match input {
        MinimapInput::Diff { layout, new_side, old_side: Some(old) } if ready(layout) =>
            render(layout, new_side, old),
        _ => fallback(layout),
    }
}";
        let file = parse("rust", src);
        let locals: Vec<_> = file
            .symbols
            .iter()
            .filter(|sym| sym.role == ROLE_LOCAL)
            .map(|sym| file.strings[idx(sym.name)].as_str())
            .collect();
        assert_eq!(locals, ["layout", "new_side", "old"]);
        let layouts = named(&file, "layout");
        for (site, expected) in [
            ("ready(", layouts[1]),
            ("render(", layouts[1]),
            ("fallback(", layouts[0]),
        ] {
            let byte = u32::try_from(src.find(site).unwrap() + site.len()).unwrap();
            assert_eq!(
                resolve_name(&file, expected.name, byte),
                Some(symbol_id(&file, expected)),
                "{site}"
            );
        }
    }

    #[test]
    fn rust_match_arm_distinguishes_constants_and_alternatives() {
        let src = "const _LIMIT: u8 = 1;
fn check(n: Option<u8>) {
    match n {
        Some(_LIMIT) | None => (),
        Some(LOW..=HIGH) => (),
        Some(_side @ 2) | Some(_side @ 3) => use_side(_side),
        Some(value) => use_value(value)
    }
}";
        let file = parse("rust", src);
        let locals: Vec<_> = file
            .symbols
            .iter()
            .filter(|sym| sym.role == ROLE_LOCAL)
            .map(|sym| file.strings[idx(sym.name)].as_str())
            .collect();
        assert_eq!(locals, ["_side", "value"]);
    }

    #[test]
    fn rust_design_snippet_addresses_match_the_note() {
        let src = "fn parse(src: &str) {\n    let name = \"x\";\n    fn inner() {\n        let name = \"y\";\n    }\n}\n";
        let file = parse("rust", src);
        let parse_sym = named(&file, "parse")
            .into_iter()
            .find(|symbol| symbol.kind == KIND_FN)
            .expect("parse");
        let parse_id = symbol_id(&file, parse_sym);
        assert_eq!(address(&file, parse_id), "#sym/fn:parse@b3");
        let outer = named(&file, "name")
            .into_iter()
            .find(|symbol| symbol.kind == KIND_VAR && symbol.name_byte == 30)
            .expect("outer name");
        let outer_id = symbol_id(&file, outer);
        assert_eq!(address(&file, outer_id), "#sym/fn:parse@b3/var:name@b30");
        let inner = named(&file, "inner")
            .into_iter()
            .find(|symbol| symbol.kind == KIND_FN)
            .expect("inner");
        let inner_id = symbol_id(&file, inner);
        assert_eq!(address(&file, inner_id), "#sym/fn:parse@b3/fn:inner@b49");
        let inner_name = named(&file, "name")
            .into_iter()
            .find(|symbol| symbol.kind == KIND_VAR && symbol.name_byte == 71)
            .expect("inner name");
        let inner_name_id = symbol_id(&file, inner_name);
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
    fn rust_macro_calls_keep_the_caller_and_source_location() {
        let src = r#"
fn click() -> bool { true }
#[test]
fn menu() {
    assert_eq!(click(), true);
    assert!(dbg!(click()));
    println!("✓ {}", click());
    let _ = vec![click(); 2];
    stringify!(click());
    dbg!(click);
}
"#;
        let file = crate::model::publish(parse("rust", src));
        let menu = symbol_id(&file, named(&file, "menu")[0]);
        let click = symbol_id(&file, named(&file, "click")[0]);
        let calls: Vec<_> = file
            .sites
            .iter()
            .filter(|site| site.ref_kind == REF_CALL && site.target == click)
            .map(|site| (site.origin, site.start))
            .collect();
        let expected: Vec<_> = src
            .match_indices("click()")
            .skip(1)
            .take(4)
            .map(|(at, _)| (menu, u32::try_from(at).unwrap()))
            .collect();
        assert_eq!(calls, expected);
    }

    #[test]
    fn rust_macro_patterns_and_format_labels_are_not_calls_or_writes() {
        let src = r#"
fn check(label: bool) {
    std :: assert!(matches!(send(), Err(Failure(_))));
    println!("{label}", label = ui.render::<bool>());
    debug_assert_eq!(crate::read(), true);
    custom::info!(quoted());
}
"#;
        let file = parse("rust", src);
        let calls: Vec<_> = file
            .sites
            .iter()
            .filter(|site| site.ref_kind == REF_CALL)
            .map(|site| (file.strings[idx(site.name)].as_str(), site.form))
            .collect();
        assert!(
            calls.contains(&("send", crate::model::CALL_BARE)),
            "{calls:?}"
        );
        assert!(
            calls.contains(&("render", crate::model::CALL_METHOD)),
            "{calls:?}"
        );
        assert!(
            calls.contains(&("read", crate::model::CALL_SCOPED)),
            "{calls:?}"
        );
        assert!(
            !calls
                .iter()
                .any(|(name, _)| matches!(*name, "Err" | "Failure" | "quoted"))
        );
        assert!(
            !file
                .sites
                .iter()
                .any(|site| file.strings[idx(site.name)] == "label")
        );
    }

    #[test]
    fn rust_call_resolves_inside_the_file() {
        let src = "fn caller() { target(); }\nfn target() {}\n";
        let file = parse("rust", src);
        let call = file
            .sites
            .iter()
            .find(|site| site.ref_kind == REF_CALL && file.strings[idx(site.name)] == "target")
            .expect("call");
        let target = resolve_name(&file, call.name, call.start).expect("resolved");
        assert_eq!(file.strings[idx(file.symbols[idx(target)].name)], "target");
        assert_eq!(file.symbols[idx(target)].kind, KIND_FN);
    }

    #[test]
    fn python_nested_function_and_class_method() {
        let src = "class Box:\n    def hello(self, name):\n        value = name\n        def inner():\n            return value\n";
        let file = parse("python", src);
        let hello = named(&file, "hello").into_iter().next().expect("hello");
        assert_eq!(hello.kind, KIND_FN);
        let parent = &file.symbols[idx(hello.parent)];
        assert_eq!(file.strings[idx(parent.name)], "Box");
        let inner = named(&file, "inner").into_iter().next().expect("inner");
        let inner_parent = &file.symbols[idx(inner.parent)];
        assert_eq!(file.strings[idx(inner_parent.name)], "hello");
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

    #[test]
    fn python_else_assignment_is_the_same_local() {
        let src = "\
def other():
    encrypted_token = 0

def create(raw_token, auth_session):
    encrypted_token: str | None = None
    if auth_session is not None:
        if auth_session.public_key is not None:
            encrypted_token = seal(auth_session.public_key, raw_token)
        else:
            encrypted_token = encrypt(raw_token)
    def assign():
        auth_session.encrypted_token = encrypted_token
        return encrypted_token  # closed
    return encrypted_token  # created
";
        let file = published(src);
        assert_eq!(
            vars_named(&file, "encrypted_token"),
            2,
            "other and create each have one local, {:?}",
            dump_symbols(&file)
        );
        let create = var_id(&file, "encrypted_token", "create");
        let symbol = &file.symbols[idx(create)];
        assert_eq!(symbol.role, ROLE_LOCAL);
        let ret = at(src, "encrypted_token  # created");
        assert!(
            symbol.span_start <= ret && ret < symbol.scope_end,
            "the local covers the function, span {}..{}",
            symbol.span_start,
            symbol.scope_end
        );
        for needle in [
            "encrypted_token = seal",
            "encrypted_token = encrypt",
            "encrypted_token  # closed",
            "encrypted_token  # created",
        ] {
            let site = site_named(&file, src, needle, "encrypted_token");
            assert_eq!(
                site.target, create,
                "{needle} is this local, kind {}",
                site.ref_kind
            );
        }
        assert_eq!(
            site_named(&file, src, "encrypted_token = encrypt", "encrypted_token").ref_kind,
            REF_WRITE
        );
        assert_eq!(
            site_named(&file, src, "encrypted_token  # created", "encrypted_token").ref_kind,
            REF_READ
        );
        let dotted = at(src, "auth_session.encrypted_token");
        let attr = dotted + u32::try_from("auth_session.".len()).expect("dot");
        let attr_site = file
            .sites
            .iter()
            .find(|site| site.start == attr)
            .expect("attribute");
        assert_ne!(
            attr_site.target, create,
            "the attribute is not the local variable"
        );
    }

    #[test]
    fn python_branch_assignment_covers_the_rest_of_the_function() {
        let src = "\
def other():
    encrypted_token = 0

def create(raw_token, auth_session):
    if auth_session is not None:
        if auth_session.public_key is not None:
            encrypted_token = seal(raw_token)
        else:
            encrypted_token = encrypt(raw_token)
    return encrypted_token
";
        let file = published(src);
        assert_eq!(vars_named(&file, "encrypted_token"), 2);
        let create = var_id(&file, "encrypted_token", "create");
        assert_eq!(
            site_named(&file, src, "encrypted_token = encrypt", "encrypted_token").target,
            create
        );
        assert_eq!(
            site_named(&file, src, "return encrypted_token", "encrypted_token").target,
            create
        );
        let symbol = &file.symbols[idx(create)];
        let else_at = at(src, "encrypted_token = encrypt");
        assert!(symbol.span_start <= else_at && else_at < symbol.scope_end);
    }

    #[test]
    fn python_nested_assignment_is_a_different_local() {
        let src = "\
def create():
    encrypted_token = 1
    def inner():
        encrypted_token = 2
        return encrypted_token  # inner
    return encrypted_token  # outer
";
        let file = published(src);
        assert_eq!(vars_named(&file, "encrypted_token"), 2);
        let outer = var_id(&file, "encrypted_token", "create");
        let inner = var_id(&file, "encrypted_token", "inner");
        assert_ne!(outer, inner);
        assert_eq!(
            site_named(&file, src, "encrypted_token  # inner", "encrypted_token").target,
            inner
        );
        assert_eq!(
            site_named(&file, src, "encrypted_token  # outer", "encrypted_token").target,
            outer
        );
    }

    #[test]
    fn python_reassigning_a_parameter_is_that_parameter() {
        let src = "\
def create(encrypted_token, raw_token):
    if encrypted_token:
        encrypted_token = encrypt(encrypted_token)
    else:
        encrypted_token = seal(encrypted_token)
    return encrypted_token
";
        let file = published(src);
        assert_eq!(vars_named(&file, "encrypted_token"), 1);
        let param = var_id(&file, "encrypted_token", "create");
        assert_eq!(file.symbols[idx(param)].role, ROLE_PARAM);
        assert_eq!(
            site_named(&file, src, "encrypted_token = seal", "encrypted_token").target,
            param
        );
        assert_eq!(
            site_named(&file, src, "if encrypted_token", "encrypted_token").target,
            param
        );
    }

    #[test]
    fn python_loop_reuses_the_function_local() {
        let src = "\
def other():
    name = 0

def create(items):
    name = 1
    for name in items:
        pass
    return name
";
        let file = published(src);
        assert_eq!(vars_named(&file, "name"), 2);
        let create = var_id(&file, "name", "create");
        let for_at = at(src, "for name in") + u32::try_from("for ".len()).expect("for");
        let site = file
            .sites
            .iter()
            .find(|site| site.start == for_at)
            .expect("loop target");
        assert_eq!(site.ref_kind, REF_WRITE);
        assert_eq!(site.target, create);
        assert_eq!(site_named(&file, src, "return name", "name").target, create);
    }

    #[test]
    fn python_class_alias_stays_unique_after_later_assignments() {
        let src = "\
class C:
    with resource as x:
        pass
    x = None
    def update(self):
        self.x = 2
        return self.x
";
        let file = published(src);
        let fields: Vec<_> = file
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| s.kind == crate::model::KIND_FIELD && file.strings[idx(s.name)] == "x")
            .collect();
        assert_eq!(fields.len(), 1);
        let field = u32::try_from(fields[0].0).expect("field id");
        assert_eq!(fields[0].1.name_byte, at(src, "x:"));
        for needle in ["x = None", "self.x = 2"] {
            let write = site_named(&file, src, needle, "x");
            assert_eq!(write.ref_kind, REF_WRITE);
            assert_eq!(write.target, field);
        }
        assert_eq!(site_named(&file, src, "return self.x", "x").target, field);
    }

    #[test]
    fn python_with_alias_does_not_capture_sibling_or_import() {
        let src = "\
from shared import handle
def load(resource):
    with resource as handle:
        return handle  # local
def sibling():
    return handle  # external
";
        let file = published(src);
        let local = var_id(&file, "handle", "load");
        assert_eq!(
            site_named(&file, src, "handle  # local", "handle").target,
            local
        );
        for needle in ["import handle", "handle  # external"] {
            let site = site_named(&file, src, needle, "handle");
            assert_ne!(site.target, local);
            assert_ne!(
                crate::resolve_kept(&file, site.name, site.start, |_| true).unique(),
                Some(local)
            );
        }
    }

    #[test]
    fn python_with_alias_reuses_class_field() {
        let src = "\
class C:
    x = None
    with resource as x:
        pass
    def read(self):
        return self.x
";
        let file = published(src);
        let fields: Vec<_> = file
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| s.kind == crate::model::KIND_FIELD && file.strings[idx(s.name)] == "x")
            .collect();
        assert_eq!(fields.len(), 1);
        let field = u32::try_from(fields[0].0).expect("field id");
        let alias = site_named(&file, src, "as x:", "x");
        assert_eq!(alias.ref_kind, REF_WRITE);
        assert_eq!(alias.target, field);
        assert_eq!(site_named(&file, src, "self.x", "x").target, field);
    }

    #[test]
    fn python_with_alias_unwraps_only_plain_names() {
        let src = "\
async def load(resource, existing):
    async with resource as ((existing)), resource as (local):
        consume(local)
    with resource as obj.field, resource as (left, right):
        pass
";
        let file = published(src);
        let alias = site_named(&file, src, "((existing))", "existing");
        assert_eq!(alias.ref_kind, REF_WRITE);
        assert_eq!(alias.target, var_id(&file, "existing", "load"));
        assert_eq!(
            site_named(&file, src, "consume(local)", "local").target,
            var_id(&file, "local", "load")
        );
        for name in ["obj", "field", "left", "right"] {
            assert_eq!(vars_named(&file, name), 0);
        }
    }

    #[test]
    fn python_with_alias_belongs_to_the_function() {
        let src = "\
def other(fo):
    return fo

def load(resource):
    with resource as fo:
        consume(fo)
    return fo  # after
";
        let file = published(src);
        assert_eq!(vars_named(&file, "fo"), 2);
        let local = var_id(&file, "fo", "load");
        assert_ne!(local, var_id(&file, "fo", "other"));
        assert_eq!(file.symbols[idx(local)].name_byte, at(src, "fo:"));
        for needle in ["consume(fo)", "return fo  # after"] {
            assert_eq!(site_named(&file, src, needle, "fo").target, local);
        }
    }

    #[test]
    fn python_with_alias_reuses_a_parameter_as_a_write() {
        let src = "def load(resource, fo):\n    with resource as fo:\n        return fo\n";
        let file = published(src);
        assert_eq!(vars_named(&file, "fo"), 1);
        let param = var_id(&file, "fo", "load");
        let alias = site_named(&file, src, "as fo:", "fo");
        assert_eq!(alias.target, param);
        assert_eq!(alias.ref_kind, REF_WRITE);
        assert_eq!(site_named(&file, src, "return fo", "fo").target, param);
    }

    fn published(src: &str) -> crate::model::PackedFile {
        crate::model::publish(parse("python", src))
    }

    fn at(src: &str, needle: &str) -> u32 {
        let found = src
            .find(needle)
            .unwrap_or_else(|| panic!("missing {needle}"));
        u32::try_from(found).expect("byte offset")
    }

    fn parent_name<'a>(
        file: &'a crate::model::PackedFile,
        symbol: &crate::model::PackedSym,
    ) -> &'a str {
        if symbol.parent == NONE {
            return "";
        }
        let parent = &file.symbols[idx(symbol.parent)];
        file.strings[idx(parent.name)].as_str()
    }

    fn var_id(file: &crate::model::PackedFile, name: &str, parent: &str) -> u32 {
        let pos = file
            .symbols
            .iter()
            .position(|symbol| {
                file.strings[idx(symbol.name)] == name
                    && symbol.kind == KIND_VAR
                    && parent_name(file, symbol) == parent
            })
            .unwrap_or_else(|| panic!("missing {name} in {parent}, {:?}", dump_symbols(file)));
        u32::try_from(pos).expect("symbol id")
    }

    fn vars_named(file: &crate::model::PackedFile, name: &str) -> usize {
        file.symbols
            .iter()
            .filter(|symbol| file.strings[idx(symbol.name)] == name && symbol.kind == KIND_VAR)
            .count()
    }

    fn site_named<'a>(
        file: &'a crate::model::PackedFile,
        src: &str,
        needle: &str,
        name: &str,
    ) -> &'a crate::model::PackedSite {
        let region = at(src, needle);
        let within = needle
            .find(name)
            .unwrap_or_else(|| panic!("{name} missing in {needle}"));
        let start = region + u32::try_from(within).expect("name offset");
        file.sites
            .iter()
            .find(|site| site.start == start)
            .unwrap_or_else(|| panic!("no site at {needle}, sites {:?}", site_dump(file)))
    }

    fn site_dump(file: &crate::model::PackedFile) -> Vec<String> {
        file.sites
            .iter()
            .map(|site| {
                format!(
                    "{} {} @{} -> {}",
                    crate::model::ref_name(site.ref_kind),
                    file.strings[idx(site.name)],
                    site.start,
                    site.target
                )
            })
            .collect()
    }

    fn colliding_bytes(file: &crate::model::PackedFile) -> Vec<(u32, Vec<String>)> {
        let mut groups: HashMap<u32, Vec<String>> = HashMap::new();
        for symbol in &file.symbols {
            groups.entry(symbol.name_byte).or_default().push(format!(
                "{}:{}:{}",
                crate::model::kind_name(symbol.kind),
                crate::model::role_name(symbol.role),
                file.strings[idx(symbol.name)]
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
        let file = parse("javascript", "items.map(x => x + 1);\n");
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
        let named_arrow = parse("javascript", "const f = x => x + 1;\n");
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
        let parenthesized = parse("javascript", "items.map((x) => x + 1);\n");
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
        let async_arrow = parse("javascript", "items.map(async x => x);\n");
        assert!(
            colliding_bytes(&async_arrow).is_empty(),
            "async starts before the parameter, {:?}",
            dump_symbols(&async_arrow)
        );
        let anon = parse("javascript", "describe('x', function () {});\n");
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
                    file.strings[idx(symbol.name)],
                    symbol.name_byte,
                    address(file, u32::try_from(index).unwrap_or(crate::model::NONE))
                )
            })
            .collect()
    }

    #[test]
    fn whole_line_index_respects_indentation_and_trailing_newline() {
        let file = parse("rust", "fn outer() {\n  fn inner() {\n    run();\n  }\n}\n");
        let outer = symbol_id(&file, named(&file, "outer")[0]);
        let inner = symbol_id(&file, named(&file, "inner")[0]);
        // Both closing braces end before the newline. The outer span
        // covers the indentation and newline around the inner declaration.
        assert_eq!(file.line_index, [outer, outer, inner, outer, NONE, NONE]);
    }

    #[test]
    fn syntax_spans_nest_and_scopes_overlap() {
        let src = "fn outer() {\n    let name = 1;\n    fn inner() {}\n    let later = name;\n}\n";
        let file = parse("rust", src);
        let inner = named(&file, "inner")
            .into_iter()
            .find(|symbol| symbol.kind == KIND_FN)
            .expect("inner");
        let byte = inner.span_end;
        let linear = innermost_linear(&file.symbols, byte).expect("syntax");
        let indexed = innermost(&file, byte).expect("syntax walk");
        assert_eq!(linear, indexed, "{:?}", dump_symbols(&file));
        assert_eq!(file.symbols[idx(indexed)].kind, KIND_FN);
        let scopes = scope_span_order(&file);
        let walked = innermost_scope(&file, &scopes, byte);
        let tight = tightest_scope(&file, byte).expect("scope");
        assert_eq!(file.symbols[idx(tight)].kind, KIND_VAR);
        assert_ne!(walked, Some(tight), "{:?}", dump_symbols(&file));
        let use_of_name = file
            .sites
            .iter()
            .find(|site| {
                site.ref_kind == crate::model::REF_READ && file.strings[idx(site.name)] == "name"
            })
            .expect("read");
        let target = resolve_name(&file, use_of_name.name, use_of_name.start).expect("local");
        assert_eq!(file.symbols[idx(target)].kind, KIND_VAR);
        assert_eq!(file.strings[idx(file.symbols[idx(target)].name)], "name");
    }

    #[test]
    fn jsx_component_calls_only_count_opening_names() {
        let src = "function Page() { return <div><Input title={Label} /><Label>Hi</Label></div> }";
        for grammar in ["javascript", "tsx"] {
            let file = parse(grammar, src);
            let calls: Vec<_> = file
                .sites
                .iter()
                .filter(|site| site.ref_kind == REF_CALL)
                .map(|site| &src[idx(site.start)..idx(site.end)])
                .collect();
            assert_eq!(calls, ["Input", "Label"], "{grammar}");
        }
    }

    #[test]
    fn jsx_component_local_values_stay_references() {
        for src in [
            "const Card = memo(Other); function Page() { return <Card />; }",
            "function Page() { return <Card />; } const Card = memo(Other);",
            "class Card extends React.Component {} function Page() { return <Card />; }",
        ] {
            let file = crate::model::publish(parse("tsx", src));
            let site = site_named(&file, src, "<Card", "Card");
            assert_eq!(site.ref_kind, REF_READ, "{src}");
            assert_eq!(
                idx(file.symbols[idx(site.target)].name_byte),
                src.find(" Card ").unwrap() + 1
            );
        }
    }

    #[test]
    fn javascript_class_method_and_nested_function() {
        let src = "class Greeter {\n  hello(name) {\n    const value = name;\n    return value;\n  }\n}\nfunction outer() {\n  function inner() {}\n}\n";
        let file = parse("javascript", src);
        let hello = named(&file, "hello").into_iter().next().expect("hello");
        let parent = &file.symbols[idx(hello.parent)];
        assert_eq!(file.strings[idx(parent.name)], "Greeter");
        let inner = named(&file, "inner").into_iter().next().expect("inner");
        let inner_parent = &file.symbols[idx(inner.parent)];
        assert_eq!(file.strings[idx(inner_parent.name)], "outer");
        assert!(
            named(&file, "value")
                .iter()
                .any(|symbol| symbol.kind == KIND_VAR)
        );
    }

    #[test]
    fn loop_go_range_writes_the_existing_target_only() {
        let src = "package a\nfunc f(xs []int, i int) { for i = range xs { read(i) } }";
        let file = crate::model::publish(parse("go", src));
        let write = site_named(&file, src, "i = range", "i");
        assert_eq!(write.ref_kind, REF_WRITE);
        assert_eq!(write.target, site_named(&file, src, "read(i)", "i").target);
        assert_eq!(site_named(&file, src, "range xs", "xs").ref_kind, REF_READ);
    }

    #[test]
    fn loop_java_qualified_field_is_distinct_from_the_loop_local() {
        let src =
            "class A { int item; void f(int[] xs) { for (int item : xs) this.item = item; } }";
        let file = crate::model::publish(parse("java", src));
        let field = site_named(&file, src, "this.item", "item");
        let local = site_named(&file, src, "= item", "item");
        assert_eq!(file.symbols[idx(field.target)].name_byte, at(src, "item;"));
        assert_eq!(file.symbols[idx(local.target)].name_byte, at(src, "item :"));
        assert_eq!(field.ref_kind, REF_WRITE);
        assert_eq!(local.ref_kind, REF_READ);
    }

    #[test]
    fn loop_swift_empty_body_still_declares_the_iteration_variable() {
        let src = "func f(item: [Int]) { for item in item {} }";
        let file = crate::model::publish(parse("swift", src));
        assert_eq!(named(&file, "item").len(), 2);
        let outer = site_named(&file, src, "in item", "item");
        assert_eq!(file.symbols[idx(outer.target)].name_byte, at(src, "item:"));
    }

    #[test]
    fn loop_java_local_does_not_hide_a_method_call() {
        let src = "class A { void item() {} void f(int[] xs) { for (int item : xs) item(); } }";
        let file = crate::model::publish(parse("java", src));
        let call = site_named(&file, src, "item();", "item");
        assert_ne!(call.target, NONE);
        assert_eq!(
            file.symbols[idx(call.target)].name_byte,
            at(src, "item() {}")
        );
    }

    #[test]
    fn loop_go_initializer_reads_the_range_variable_before_shadowing() {
        let src = "package a\nfunc f(xs []int) { for _, tt := range xs { var tt = tt; read(tt) } }";
        let file = crate::model::publish(parse("go", src));
        let init = site_named(&file, src, "= tt;", "tt");
        let read = site_named(&file, src, "read(tt)", "tt");
        assert_eq!(file.symbols[idx(init.target)].name_byte, at(src, "tt :="));
        assert_eq!(file.symbols[idx(read.target)].name_byte, at(src, "tt ="));
    }

    #[test]
    fn java_overloads_share_a_parent_and_differ_by_byte() {
        let src = "class Box {\n  int get(int i) { return i; }\n  int get(int i, int j) { return i; }\n}\n";
        let file = parse("java", src);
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
                .map(|s| &file.strings[idx(s.name)])
                .collect::<Vec<_>>()
        );
        assert_eq!(gets[0].parent, gets[1].parent);
        assert_ne!(gets[0].name_byte, gets[1].name_byte);
    }

    #[test]
    fn go_methods_attach_to_the_receiver_type() {
        let src =
            "type Server struct{}\nfunc (s *Server) Listen() {}\nfunc (c *Client) Close() {}\n";
        let file = parse("go", src);
        let listen = named(&file, "Listen").into_iter().next().expect("Listen");
        let parent = &file.symbols[idx(listen.parent)];
        assert_eq!(file.strings[idx(parent.name)], "Server");
        let close = named(&file, "Close").into_iter().next().expect("Close");
        let close_parent = &file.symbols[idx(close.parent)];
        assert_eq!(file.strings[idx(close_parent.name)], "Client");
    }

    #[test]
    fn c_function_struct_and_parameter() {
        let src = "struct Greeter { int name; };\nint hello(int name) { return name; }\n";
        let file = parse("c", src);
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

    #[test]
    fn rust_assignment_and_struct_literal_split_reads_and_writes() {
        let src = "\
struct Nav { deferred_nav: u8 }
impl Nav {
    fn touch(&mut self) {
        let mut local = 1;
        let shown = local;
        local = 2;
        local += 3;
        let _ = self.deferred_nav;
        self.deferred_nav = 4;
        self.deferred_nav += 5;
        (local) = 4;
        (self.deferred_nav) = 7;
        let built = Nav { deferred_nav: 6 };
        let Nav { deferred_nav: pulled } = built;
        let _ = pulled;
        let _ = shown;
    }
}
";
        let file = parse("rust", src);
        let uses = |name: &str| -> Vec<u8> {
            file.sites
                .iter()
                .filter(|site| file.strings[idx(site.name)] == name)
                .map(|site| site.ref_kind)
                .collect()
        };
        let read = crate::model::REF_READ;
        let write = crate::model::REF_WRITE;
        assert_eq!(
            uses("local"),
            vec![read, write, write, write],
            "local is read once, then assigned three times, {:?}",
            dump_sites(&file, src)
        );
        assert_eq!(
            uses("deferred_nav"),
            vec![read, write, write, write, write, read],
            "field read, three assignments, a struct literal, then a pattern, {:?}",
            dump_sites(&file, src)
        );
        assert_eq!(uses("pulled"), vec![read]);
        assert_eq!(uses("shown"), vec![read]);
        assert!(
            uses("self").iter().all(|kind| *kind == read),
            "the receiver of a field write stays a read, {:?}",
            dump_sites(&file, src)
        );
    }

    fn dump_sites(file: &crate::model::PackedFile, src: &str) -> Vec<String> {
        file.sites
            .iter()
            .map(|site| {
                let name = file.strings[idx(site.name)].as_str();
                let start = usize::try_from(site.start).unwrap_or(0).min(src.len());
                let end = usize::try_from(site.end).unwrap_or(0).min(src.len());
                format!(
                    "{} {name} {:?}",
                    crate::model::ref_name(site.ref_kind),
                    &src[start..end]
                )
            })
            .collect()
    }
}
