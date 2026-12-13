//! Syntax-only Rust receiver-type resolution for method calls.
//!
//! Resolves `receiver.method(...)` when `receiver`'s type is explicitly
//! declared in the Rust AST (parameter type, `let` annotation, struct literal,
//! struct field on a typed receiver, or closure parameter passed to a function
//! whose parameter carries a `Fn`/`FnMut`/`FnOnce` signature) and when that
//! receiver type uniquely owns one indexed method of that name.
//!
//! Unknown receivers stay unresolved: this never guesses by display name alone.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;

use reviewable_model::Focus;
use reviewable_model::NONE;
use reviewable_model::address::parse as parse_address;
use reviewable_model::model::REF_CALL;
use tree_sitter::Node;
use tree_sitter::Parser;

use super::Symbol;
use super::SymbolIndex;
use super::modules::ResolvedCall;
use super::modules::SpanHit;
use super::modules::SpanTarget;

type CallbackKey = (Option<String>, String, usize);
type CallbackParams = Vec<Option<String>>;

#[derive(Default)]
struct TypeCatalog {
    /// `(struct_name, field_name) -> Some(field_base_type)` when unique, `None` when ambiguous.
    fields: HashMap<(String, String), Option<String>>,
    /// `(owner_type, fn_name, arg_index) -> Some(closure_param_types)` when unique, `None` when ambiguous.
    callbacks: HashMap<CallbackKey, Option<CallbackParams>>,
}

impl TypeCatalog {
    fn insert_field(&mut self, owner: String, field: String, ty: String) {
        self.fields
            .entry((owner, field))
            .and_modify(|slot| {
                if slot.as_deref() != Some(ty.as_str()) {
                    *slot = None;
                }
            })
            .or_insert(Some(ty));
    }

    fn insert_callback(
        &mut self,
        owner: Option<String>,
        fn_name: String,
        arg_index: usize,
        params: Vec<Option<String>>,
    ) {
        self.callbacks
            .entry((owner, fn_name, arg_index))
            .and_modify(|slot| {
                if slot.as_ref() != Some(&params) {
                    *slot = None;
                }
            })
            .or_insert(Some(params));
    }

    fn field_type(&self, owner: &str, field: &str) -> Option<&str> {
        self.fields
            .get(&(owner.to_owned(), field.to_owned()))
            .and_then(Option::as_deref)
    }

    fn callback_params(
        &self,
        owner: Option<&str>,
        fn_name: &str,
        arg_index: usize,
    ) -> Option<&[Option<String>]> {
        self.callbacks
            .get(&(owner.map(str::to_owned), fn_name.to_owned(), arg_index))
            .and_then(Option::as_deref)
    }
}

struct MethodLookup {
    /// `type_key -> method_name -> Vec<symbol_index>`.
    methods: HashMap<(String, String), Vec<usize>>,
    /// Number of non-`impl` type definitions sharing a base type name.
    type_defs: HashMap<String, usize>,
}

impl MethodLookup {
    fn build(symbols: &[Symbol]) -> Self {
        let mut methods: HashMap<(String, String), Vec<usize>> = HashMap::new();
        let mut type_defs: HashMap<String, usize> = HashMap::new();
        for (index, symbol) in symbols.iter().enumerate() {
            if is_type_def_kind(&symbol.kind) {
                let key = type_key(&symbol.name);
                if !key.is_empty() {
                    *type_defs.entry(key.to_owned()).or_insert(0) += 1;
                }
            }
            if !symbol.is_function() {
                continue;
            }
            let Some(owner) = parent_type_key(&symbol.address) else {
                continue;
            };
            methods
                .entry((owner, symbol.name.clone()))
                .or_default()
                .push(index);
        }
        Self { methods, type_defs }
    }

    fn resolve(
        &self,
        receiver_type: &str,
        method: &str,
        from_file: &str,
        symbols: &[Symbol],
    ) -> Option<usize> {
        let key = type_key(receiver_type);
        if key.is_empty() {
            return None;
        }
        let hits = self.methods.get(&(key.to_owned(), method.to_owned()))?;
        let [only] = hits.as_slice() else {
            return None;
        };
        let target = symbols.get(*only)?;
        let defs = self.type_defs.get(key).copied().unwrap_or(0);
        if defs <= 1 || target.path == from_file {
            Some(*only)
        } else {
            None
        }
    }
}

/// Resolves Rust method calls with explicitly declared receiver types across `files`.
pub(super) fn resolve_rust_method_calls(
    index: &SymbolIndex,
    files: &BTreeMap<String, String>,
) -> (Vec<ResolvedCall>, Vec<SpanHit>) {
    let mut parser = Parser::new();
    if parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .is_err()
    {
        return (Vec::new(), Vec::new());
    }
    let mut parsed = Vec::with_capacity(files.len());
    let mut catalog = TypeCatalog::default();
    for (path, source) in files {
        let Some(tree) = parser.parse(source, None) else {
            continue;
        };
        collect_catalog(tree.root_node(), source, None, &mut catalog);
        parsed.push((path.as_str(), source.as_str(), tree));
    }
    let lookup = MethodLookup::build(&index.symbols);
    let mut calls = Vec::new();
    let mut spans = Vec::new();
    let mut seen: HashSet<(String, u32)> = HashSet::new();
    for (path, source, tree) in &parsed {
        let mut walker = FileWalker {
            index,
            catalog: &catalog,
            lookup: &lookup,
            path,
            src: source,
            impl_owner: None,
            scopes: vec![HashMap::new()],
            calls: &mut calls,
            spans: &mut spans,
            seen: &mut seen,
        };
        walker.walk(tree.root_node());
    }
    (calls, spans)
}

fn collect_catalog(node: Node<'_>, src: &str, impl_owner: Option<&str>, catalog: &mut TypeCatalog) {
    match node.kind() {
        "struct_item" => {
            if let Some(name) = node.child_by_field_name("name").map(|n| text(src, n))
                && !name.is_empty()
                && let Some(body) = node.child_by_field_name("body")
                && body.kind() == "field_declaration_list"
            {
                let mut cursor = body.walk();
                for child in body.named_children(&mut cursor) {
                    if child.kind() != "field_declaration" {
                        continue;
                    }
                    let Some(field) = child.child_by_field_name("name").map(|n| text(src, n))
                    else {
                        continue;
                    };
                    let Some(ty_node) = child.child_by_field_name("type") else {
                        continue;
                    };
                    if let Some(ty) = base_type_name(ty_node, src) {
                        catalog.insert_field(name.to_owned(), field.to_owned(), ty);
                    }
                }
            }
            return;
        }
        "impl_item" => {
            let owner = impl_owner_name(node, src);
            if let Some(body) = node.child_by_field_name("body") {
                collect_catalog(body, src, owner.as_deref(), catalog);
            }
            return;
        }
        "function_item" | "function_signature_item" => {
            collect_fn_callbacks(node, src, impl_owner, catalog);
        }
        _ => {}
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_catalog(child, src, impl_owner, catalog);
    }
}

fn collect_fn_callbacks(
    fn_node: Node<'_>,
    src: &str,
    impl_owner: Option<&str>,
    catalog: &mut TypeCatalog,
) {
    let Some(fn_name) = fn_node.child_by_field_name("name").map(|n| text(src, n)) else {
        return;
    };
    if fn_name.is_empty() {
        return;
    }
    let Some(params_node) = fn_node.child_by_field_name("parameters") else {
        return;
    };
    let generic_bounds = collect_generic_fn_bounds(fn_node, src);
    let mut arg_index = 0usize;
    let mut cursor = params_node.walk();
    for child in params_node.named_children(&mut cursor) {
        if child.kind() == "self_parameter" {
            continue;
        }
        if child.kind() != "parameter" {
            continue;
        }
        if let Some(ty_node) = child.child_by_field_name("type")
            && let Some(param_types) = extract_callback_param_types(ty_node, &generic_bounds, src)
        {
            catalog.insert_callback(
                impl_owner.map(str::to_owned),
                fn_name.to_owned(),
                arg_index,
                param_types,
            );
        }
        arg_index += 1;
    }
}

fn collect_generic_fn_bounds(fn_node: Node<'_>, src: &str) -> HashMap<String, Vec<Option<String>>> {
    let mut bounds = HashMap::new();
    if let Some(type_params) = fn_node.child_by_field_name("type_parameters") {
        let mut cursor = type_params.walk();
        for child in type_params.named_children(&mut cursor) {
            if child.kind() != "constrained_type_parameter" {
                continue;
            }
            let Some(left) = child.child_by_field_name("left").map(|n| text(src, n)) else {
                continue;
            };
            if let Some(bound_node) = child.child_by_field_name("bounds")
                && let Some(types) = fn_trait_param_types(bound_node, src)
            {
                bounds.insert(left.to_owned(), types);
            }
        }
    }
    let mut cursor = fn_node.walk();
    for child in fn_node.named_children(&mut cursor) {
        if child.kind() != "where_clause" {
            continue;
        }
        let mut predicates = child.walk();
        for pred in child.named_children(&mut predicates) {
            if pred.kind() != "where_predicate" {
                continue;
            }
            let Some(left) = pred.child_by_field_name("left").map(|n| text(src, n)) else {
                continue;
            };
            if let Some(bound_node) = pred.child_by_field_name("bounds")
                && let Some(types) = fn_trait_param_types(bound_node, src)
            {
                bounds.insert(left.to_owned(), types);
            }
        }
    }
    bounds
}

fn extract_callback_param_types(
    ty_node: Node<'_>,
    generic_bounds: &HashMap<String, Vec<Option<String>>>,
    src: &str,
) -> Option<Vec<Option<String>>> {
    if let Some(types) = fn_trait_param_types(ty_node, src) {
        return Some(types);
    }
    if ty_node.kind() == "type_identifier" {
        return generic_bounds.get(text(src, ty_node)).cloned();
    }
    if ty_node.kind() == "reference_type"
        && let Some(inner) = ty_node.child_by_field_name("type")
    {
        return extract_callback_param_types(inner, generic_bounds, src);
    }
    None
}

fn fn_trait_param_types(node: Node<'_>, src: &str) -> Option<Vec<Option<String>>> {
    match node.kind() {
        "function_type" => {
            if let Some(trait_node) = node.child_by_field_name("trait") {
                let trait_name = base_type_name(trait_node, src)?;
                if !matches!(trait_name.as_str(), "Fn" | "FnMut" | "FnOnce") {
                    return None;
                }
            }
            let params = node.child_by_field_name("parameters")?;
            Some(collect_param_node_types(params, src))
        }
        "abstract_type" | "dynamic_type" => {
            let inner = node.child_by_field_name("trait")?;
            fn_trait_param_types(inner, src)
        }
        "reference_type" | "parenthesized_type" => {
            let inner = node
                .child_by_field_name("type")
                .or_else(|| first_named_child(node))?;
            fn_trait_param_types(inner, src)
        }
        "higher_ranked_trait_bound" | "trait_bounds" | "bounded_type" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if let Some(found) = fn_trait_param_types(child, src) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn collect_param_node_types(params: Node<'_>, src: &str) -> Vec<Option<String>> {
    let mut out = Vec::new();
    let mut cursor = params.walk();
    for child in params.named_children(&mut cursor) {
        let ty_node = if child.kind() == "parameter" {
            child.child_by_field_name("type").unwrap_or(child)
        } else {
            child
        };
        out.push(base_type_name(ty_node, src));
    }
    out
}

struct FileWalker<'a> {
    index: &'a SymbolIndex,
    catalog: &'a TypeCatalog,
    lookup: &'a MethodLookup,
    path: &'a str,
    src: &'a str,
    impl_owner: Option<String>,
    scopes: Vec<HashMap<String, Option<String>>>,
    calls: &'a mut Vec<ResolvedCall>,
    spans: &'a mut Vec<SpanHit>,
    seen: &'a mut HashSet<(String, u32)>,
}

impl FileWalker<'_> {
    fn walk(&mut self, node: Node<'_>) {
        match node.kind() {
            "impl_item" => {
                let saved = self.impl_owner.clone();
                self.impl_owner = impl_owner_name(node, self.src);
                self.walk_children(node);
                self.impl_owner = saved;
                return;
            }
            "function_item" => {
                self.scopes.push(HashMap::new());
                if let Some(params) = node.child_by_field_name("parameters") {
                    self.bind_fn_params(params);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.walk(body);
                }
                self.scopes.pop();
                return;
            }
            "block" => {
                self.scopes.push(HashMap::new());
                self.walk_children(node);
                self.scopes.pop();
                return;
            }
            "let_declaration" => {
                if let Some(value) = node.child_by_field_name("value") {
                    self.walk(value);
                }
                let ty = node
                    .child_by_field_name("type")
                    .and_then(|ty| base_type_name(ty, self.src))
                    .or_else(|| {
                        node.child_by_field_name("value")
                            .and_then(|value| self.infer_expr_type(value))
                    });
                if let Some(pat) = node.child_by_field_name("pattern") {
                    self.bind_pattern(pat, ty);
                }
                return;
            }
            "closure_expression" => {
                self.walk_closure(node, None);
                return;
            }
            "call_expression" => {
                self.handle_call(node);
                return;
            }
            _ => {}
        }
        self.walk_children(node);
    }

    fn walk_children(&mut self, node: Node<'_>) {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.walk(child);
        }
    }

    fn bind_fn_params(&mut self, params: Node<'_>) {
        let mut cursor = params.walk();
        for child in params.named_children(&mut cursor) {
            if child.kind() != "parameter" {
                continue;
            }
            let ty = child
                .child_by_field_name("type")
                .and_then(|ty| base_type_name(ty, self.src));
            if let Some(pat) = child.child_by_field_name("pattern") {
                self.bind_pattern(pat, ty);
            }
        }
    }

    fn bind_pattern(&mut self, pat: Node<'_>, ty: Option<String>) {
        match pat.kind() {
            "identifier" => {
                let name = text(self.src, pat);
                if !name.is_empty() && name != "_" {
                    self.insert_binding(name.to_owned(), ty);
                }
            }
            "mut_pattern" | "ref_pattern" | "reference_pattern" => {
                if let Some(inner) = first_named_child(pat) {
                    self.bind_pattern(inner, ty);
                }
            }
            _ => {}
        }
    }

    fn insert_binding(&mut self, name: String, ty: Option<String>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, ty);
        }
    }

    fn lookup_var(&self, name: &str) -> Option<&str> {
        for scope in self.scopes.iter().rev() {
            if let Some(entry) = scope.get(name) {
                return entry.as_deref();
            }
        }
        None
    }

    fn handle_call(&mut self, call: Node<'_>) {
        let Some(func) = call.child_by_field_name("function") else {
            self.walk_children(call);
            return;
        };
        let (callee_owner, callee_name) = self.callee_signature_key(func);
        if func.kind() == "field_expression" {
            self.try_resolve_method_call(func);
        }
        self.walk(func);
        let Some(args) = call.child_by_field_name("arguments") else {
            return;
        };
        let mut cursor = args.walk();
        for (arg_index, arg) in args.named_children(&mut cursor).enumerate() {
            if arg.kind() == "closure_expression" {
                let inferred = callee_name.as_deref().and_then(|name| {
                    self.catalog
                        .callback_params(callee_owner.as_deref(), name, arg_index)
                });
                self.walk_closure(arg, inferred);
            } else {
                self.walk(arg);
            }
        }
    }

    fn callee_signature_key(&self, func: Node<'_>) -> (Option<String>, Option<String>) {
        match func.kind() {
            "field_expression" => {
                let owner = func
                    .child_by_field_name("value")
                    .and_then(|value| self.infer_expr_type(value));
                let name = func
                    .child_by_field_name("field")
                    .map(|field| text(self.src, field).to_owned());
                (owner, name)
            }
            "identifier" => (None, Some(text(self.src, func).to_owned())),
            "scoped_identifier" => {
                let owner = func
                    .child_by_field_name("path")
                    .map(|path| type_key(text(self.src, path)).to_owned())
                    .filter(|s| !s.is_empty());
                let name = func
                    .child_by_field_name("name")
                    .map(|name| text(self.src, name).to_owned());
                (owner, name)
            }
            "generic_function" => func
                .child_by_field_name("function")
                .map_or((None, None), |inner| self.callee_signature_key(inner)),
            _ => (None, None),
        }
    }

    fn walk_closure(&mut self, closure: Node<'_>, inferred_params: Option<&[Option<String>]>) {
        self.scopes.push(HashMap::new());
        if let Some(params) = closure.child_by_field_name("parameters") {
            let mut cursor = params.walk();
            for (index, child) in params.named_children(&mut cursor).enumerate() {
                let inferred = inferred_params
                    .and_then(|list| list.get(index))
                    .and_then(Clone::clone);
                if child.kind() == "parameter" {
                    let ty = child
                        .child_by_field_name("type")
                        .and_then(|ty| base_type_name(ty, self.src))
                        .or(inferred);
                    if let Some(pat) = child.child_by_field_name("pattern") {
                        self.bind_pattern(pat, ty);
                    }
                } else {
                    self.bind_pattern(child, inferred);
                }
            }
        }
        if let Some(body) = closure.child_by_field_name("body") {
            self.walk(body);
        }
        self.scopes.pop();
    }

    fn try_resolve_method_call(&mut self, field_expr: Node<'_>) {
        let Some(value) = field_expr.child_by_field_name("value") else {
            return;
        };
        if value.kind() == "self" {
            // Bare `self.method()` is already handled by `reviewable-model`.
            return;
        }
        let Some(field) = field_expr.child_by_field_name("field") else {
            return;
        };
        let method = text(self.src, field);
        if method.is_empty() {
            return;
        }
        let Some(recv_type) = self.infer_expr_type(value) else {
            return;
        };
        let Some(target_index) =
            self.lookup
                .resolve(&recv_type, method, self.path, &self.index.symbols)
        else {
            return;
        };
        let start = u32::try_from(field.start_byte()).unwrap_or(u32::MAX);
        let end = u32::try_from(field.end_byte()).unwrap_or(u32::MAX);
        if !self.seen.insert((self.path.to_owned(), start)) {
            return;
        }
        self.spans.push(SpanHit {
            file: self.path.to_owned(),
            start,
            end,
            target: SpanTarget::Indexed(target_index),
        });
        if let Some(caller_index) = self.caller_at(start) {
            self.calls.push(ResolvedCall {
                caller_index,
                target_index,
                path: self.path.to_owned(),
                start,
                end,
                value: false,
            });
        }
    }

    fn caller_at(&self, start: u32) -> Option<usize> {
        let file_index = *self.index.file_at.get(self.path)?;
        let file = self.index.files.get(file_index)?;
        let site =
            file.model.sites.iter().find(|site| {
                site.ref_kind == REF_CALL && site.start <= start && start < site.end
            })?;
        if site.origin == NONE {
            return None;
        }
        let file_id = u32::try_from(file_index).ok()?;
        let caller = self.index.symbol_position(file_id, site.origin)?;
        self.index
            .symbols
            .get(caller)?
            .is_function()
            .then_some(caller)
    }

    fn infer_expr_type(&self, expr: Node<'_>) -> Option<String> {
        match expr.kind() {
            "self" => self.impl_owner.clone(),
            "identifier" => self.lookup_var(text(self.src, expr)).map(str::to_owned),
            "field_expression" => {
                let base = self.infer_expr_type(expr.child_by_field_name("value")?)?;
                let field = text(self.src, expr.child_by_field_name("field")?);
                self.catalog.field_type(&base, field).map(str::to_owned)
            }
            "reference_expression" => self.infer_expr_type(expr.child_by_field_name("value")?),
            "parenthesized_expression" => self.infer_expr_type(first_named_child(expr)?),
            "struct_expression" => {
                let name = expr.child_by_field_name("name")?;
                base_type_name(name, self.src)
            }
            _ => None,
        }
    }
}

fn impl_owner_name(impl_node: Node<'_>, src: &str) -> Option<String> {
    let ty = impl_node.child_by_field_name("type")?;
    base_type_name(ty, src)
}

fn base_type_name(node: Node<'_>, src: &str) -> Option<String> {
    match node.kind() {
        "type_identifier" => {
            let name = text(src, node);
            (!name.is_empty()).then(|| name.to_owned())
        }
        "scoped_type_identifier" => {
            let name = node.child_by_field_name("name").map(|n| text(src, n))?;
            (!name.is_empty()).then(|| name.to_owned())
        }
        "generic_type" | "reference_type" => base_type_name(node.child_by_field_name("type")?, src),
        "parenthesized_type" => base_type_name(first_named_child(node)?, src),
        _ => None,
    }
}

fn first_named_child(node: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).next()
}

fn text<'a>(src: &'a str, node: Node<'_>) -> &'a str {
    let start = node.start_byte();
    let end = node.end_byte();
    if end <= src.len() && src.is_char_boundary(start) && src.is_char_boundary(end) {
        &src[start..end]
    } else {
        ""
    }
}

fn is_type_def_kind(kind: &str) -> bool {
    matches!(
        kind,
        "struct" | "enum" | "union" | "trait" | "type" | "class" | "interface"
    )
}

fn type_key(label: &str) -> &str {
    let mut ty = label
        .rsplit_once(" for ")
        .map_or(label, |(_, ty)| ty)
        .trim();
    loop {
        let before = ty;
        ty = ty.trim_start_matches(['&', '*']).trim_start();
        if ty.starts_with('\'') {
            ty = ty
                .split_once(char::is_whitespace)
                .map_or("", |(_, rest)| rest);
        }
        for prefix in ["mut ", "const ", "dyn "] {
            ty = ty.strip_prefix(prefix).unwrap_or(ty).trim_start();
        }
        if ty == before {
            break;
        }
    }
    let ty = ty.split('<').next().unwrap_or(ty);
    ty.rsplit("::").next().unwrap_or(ty).trim()
}

fn parent_type_key(address: &str) -> Option<String> {
    let parsed = parse_address(address)?;
    let Focus::Symbol { segments } = parsed.focus() else {
        return None;
    };
    let parent = segments
        .len()
        .checked_sub(2)
        .and_then(|idx| segments.get(idx))?;
    if !matches!(
        parent.kind.as_str(),
        "class" | "struct" | "enum" | "union" | "trait" | "impl" | "type" | "iface"
    ) {
        return None;
    }
    let key = type_key(&parent.name);
    (!key.is_empty()).then(|| key.to_owned())
}
