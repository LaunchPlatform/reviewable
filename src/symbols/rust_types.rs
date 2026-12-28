//! Syntax-only Rust receiver-type resolution for method calls.
//!
//! Resolves `receiver.method(...)` when `receiver`'s type is explicitly
//! declared in the Rust AST (parameter type, `let` annotation, struct literal,
//! struct field on a typed receiver, or closure parameter passed to a function
//! whose parameter carries a `Fn`/`FnMut`/`FnOnce` signature) and when that
//! receiver type uniquely owns one indexed method of that name.
//!
//! A local declared as `Option<T>` retains `T` through `.filter(...)` and
//! exposes it only to the binding inside a matching `Some` pattern.
//!
//! Unknown receivers stay unresolved: this never guesses by display name alone.

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use reviewable_model::Focus;
use reviewable_model::NONE;
use reviewable_model::address::parse as parse_address;
use reviewable_model::model::REF_CALL;
use tree_sitter::Node;

use super::Symbol;
use super::SymbolIndex;
use super::modules::ReceiverContext;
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
        if let Some(params) =
            self.callbacks
                .get(&(owner.map(str::to_owned), fn_name.to_owned(), arg_index))
        {
            return params.as_deref();
        }
        // Module-qualified free-function calls (`helpers::with_nav(...)`, `crate::with_nav(...)`)
        // have a lowercase path segment rather than a type owner.
        if let Some(path) = owner
            && path
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_lowercase())
        {
            return self
                .callbacks
                .get(&(None, fn_name.to_owned(), arg_index))
                .and_then(Option::as_deref);
        }
        None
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
    files: &[(&str, &str, tree_sitter::Tree)],
    factories: &Results<'_>,
    types: &ReceiverContext<'_>,
    cancel: &AtomicBool,
) -> (Vec<ResolvedCall>, Vec<SpanHit>) {
    let mut catalog = TypeCatalog::default();
    for (_, source, tree) in files {
        if cancel.load(Ordering::Relaxed) {
            return (Vec::new(), Vec::new());
        }
        collect_catalog(tree.root_node(), source, None, &mut catalog);
    }
    let lookup = MethodLookup::build(&index.symbols);
    let Some(results) = crate::parallel::map(
        files.iter(),
        cancel,
        |(): &mut (), (path, source, tree)| {
            let mut calls = Vec::new();
            let mut spans = Vec::new();
            let mut seen = HashSet::new();
            let mut walker = FileWalker {
                index,
                catalog: &catalog,
                lookup: &lookup,
                factories,
                types,
                path,
                src: source,
                impl_owner: None,
                scopes: vec![HashMap::new()],
                calls: &mut calls,
                spans: &mut spans,
                seen: &mut seen,
            };
            walker.walk(tree.root_node());
            (calls, spans)
        },
        |_| {},
    ) else {
        return (Vec::new(), Vec::new());
    };
    let mut calls = Vec::new();
    let mut spans = Vec::new();
    for (file_calls, file_spans) in results {
        calls.extend(file_calls);
        spans.extend(file_spans);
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
                    if let Some(ty) = base_type_name(ty_node, src, Some(name)) {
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
        "trait_item" => {
            let owner = node
                .child_by_field_name("name")
                .map(|n| text(src, n))
                .filter(|name| !name.is_empty());
            if let Some(body) = node.child_by_field_name("body") {
                collect_catalog(body, src, owner, catalog);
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
    let generic_bounds = collect_generic_fn_bounds(fn_node, src, impl_owner);
    let mut arg_index = 0usize;
    let mut cursor = params_node.walk();
    for child in params_node.named_children(&mut cursor) {
        if child.kind() == "self_parameter" || is_comment_kind(child.kind()) {
            continue;
        }
        if child.kind() != "parameter" {
            continue;
        }
        if let Some(ty_node) = child.child_by_field_name("type")
            && let Some(param_types) =
                extract_callback_param_types(ty_node, &generic_bounds, src, impl_owner)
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

fn collect_generic_fn_bounds(
    fn_node: Node<'_>,
    src: &str,
    impl_owner: Option<&str>,
) -> HashMap<String, Vec<Option<String>>> {
    let mut bounds = HashMap::new();
    if let Some(type_params) = fn_node.child_by_field_name("type_parameters") {
        let mut cursor = type_params.walk();
        for child in type_params.named_children(&mut cursor) {
            if !matches!(
                child.kind(),
                "type_parameter" | "constrained_type_parameter"
            ) {
                continue;
            }
            let Some(name) = child
                .child_by_field_name("name")
                .or_else(|| child.child_by_field_name("left"))
                .map(|n| text(src, n))
            else {
                continue;
            };
            if let Some(bound_node) = child.child_by_field_name("bounds")
                && let Some(types) = fn_trait_param_types(bound_node, src, impl_owner)
            {
                bounds.insert(name.to_owned(), types);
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
                && let Some(types) = fn_trait_param_types(bound_node, src, impl_owner)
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
    impl_owner: Option<&str>,
) -> Option<Vec<Option<String>>> {
    if let Some(types) = fn_trait_param_types(ty_node, src, impl_owner) {
        return Some(types);
    }
    if ty_node.kind() == "type_identifier" {
        return generic_bounds.get(text(src, ty_node)).cloned();
    }
    if ty_node.kind() == "reference_type"
        && let Some(inner) = ty_node.child_by_field_name("type")
    {
        return extract_callback_param_types(inner, generic_bounds, src, impl_owner);
    }
    None
}

fn fn_trait_param_types(
    node: Node<'_>,
    src: &str,
    impl_owner: Option<&str>,
) -> Option<Vec<Option<String>>> {
    match node.kind() {
        "function_type" => {
            if let Some(trait_node) = node.child_by_field_name("trait") {
                let trait_name = base_type_name(trait_node, src, impl_owner)?;
                if !matches!(trait_name.as_str(), "Fn" | "FnMut" | "FnOnce") {
                    return None;
                }
            }
            let params = node.child_by_field_name("parameters")?;
            Some(collect_param_node_types(params, src, impl_owner))
        }
        "abstract_type" | "dynamic_type" => {
            let inner = node.child_by_field_name("trait")?;
            fn_trait_param_types(inner, src, impl_owner)
        }
        "reference_type" | "parenthesized_type" => {
            let inner = node
                .child_by_field_name("type")
                .or_else(|| first_named_child(node))?;
            fn_trait_param_types(inner, src, impl_owner)
        }
        "higher_ranked_trait_bound" | "trait_bounds" | "bounded_type" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if let Some(found) = fn_trait_param_types(child, src, impl_owner) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn collect_param_node_types(
    params: Node<'_>,
    src: &str,
    impl_owner: Option<&str>,
) -> Vec<Option<String>> {
    let mut out = Vec::new();
    let mut cursor = params.walk();
    for child in params.named_children(&mut cursor) {
        if is_comment_kind(child.kind()) {
            continue;
        }
        let ty_node = if child.kind() == "parameter" {
            child.child_by_field_name("type").unwrap_or(child)
        } else {
            child
        };
        out.push(base_type_name(ty_node, src, impl_owner));
    }
    out
}

/// Keep the payload separate: a method on the Option itself must never
/// resolve to a method on the value bound by Some.
#[derive(Clone)]
pub(super) enum LocalType {
    Sequence {
        collection: &'static str,
        item: usize,
    },
    Tuple(Vec<Option<String>>),
    Declared(String, usize),
    Named(String),
    Optional(Box<Self>),
    Outcome {
        ok: Option<usize>,
        err: Option<usize>,
    },
}

pub(super) type Results<'a> = HashMap<(&'a str, u32), LocalType>;

impl LocalType {
    fn base(&self) -> &str {
        match self {
            Self::Declared(name, _) | Self::Named(name) => name,
            Self::Tuple(_) => "",
            Self::Sequence { collection, .. } => collection,
            Self::Optional(_) => "Option",
            Self::Outcome { .. } => "Result",
        }
    }
}

struct FileWalker<'a> {
    index: &'a SymbolIndex,
    catalog: &'a TypeCatalog,
    lookup: &'a MethodLookup,
    factories: &'a Results<'a>,
    types: &'a ReceiverContext<'a>,
    path: &'a str,
    src: &'a str,
    impl_owner: Option<String>,
    scopes: Vec<HashMap<String, Option<LocalType>>>,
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
                let saved_scopes = std::mem::replace(&mut self.scopes, vec![HashMap::new()]);
                if let Some(params) = node.child_by_field_name("parameters") {
                    self.bind_fn_params(params);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.walk(body);
                }
                self.scopes = saved_scopes;
                return;
            }
            "block" => {
                // Block items shadow outer functions even before the declaration.
                let items = node
                    .named_children(&mut node.walk())
                    .filter(|n| matches!(n.kind(), "const_item" | "static_item" | "function_item"))
                    .filter_map(|n| n.child_by_field_name("name"))
                    .map(|n| (text(self.src, n).to_owned(), None))
                    .collect();
                self.scopes.push(items);
                self.walk_children(node);
                self.scopes.pop();
                return;
            }
            "let_declaration" => {
                self.walk_let_declaration(node);
                return;
            }
            "for_expression" => {
                self.walk_for_expression(node);
                return;
            }
            "if_expression" => {
                self.walk_if_expression(node);
                return;
            }
            "while_expression" => {
                self.walk_while_expression(node);
                return;
            }
            "match_arm" | "last_match_arm" => {
                self.walk_match_arm(node);
                return;
            }
            "closure_expression" => {
                self.walk_closure(node, None, None);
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

    fn walk_let_declaration(&mut self, node: Node<'_>) {
        if let Some(value) = node.child_by_field_name("value") {
            self.walk(value);
        }
        if let Some(alt) = node.child_by_field_name("alternative") {
            self.walk(alt);
        }
        let ty = if let Some(ty_node) = node.child_by_field_name("type") {
            self.declared_type(ty_node)
        } else {
            node.child_by_field_name("value")
                .and_then(|value| self.infer_expr_type(value))
        };
        if let Some(pat) = node.child_by_field_name("pattern") {
            self.bind_pattern(pat, ty);
        }
    }

    fn walk_for_expression(&mut self, node: Node<'_>) {
        if let Some(value) = node.child_by_field_name("value") {
            self.walk(value);
        }
        self.scopes.push(HashMap::new());
        if let Some(pat) = node.child_by_field_name("pattern") {
            let item = node
                .child_by_field_name("value")
                .and_then(|value| self.iter_item(value));
            self.bind_pattern(pat, item);
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.walk(body);
        }
        self.scopes.pop();
    }

    fn walk_if_expression(&mut self, node: Node<'_>) {
        self.scopes.push(HashMap::new());
        if let Some(cond) = node.child_by_field_name("condition") {
            self.walk_condition(cond);
        }
        if let Some(cons) = node.child_by_field_name("consequence") {
            self.walk(cons);
        }
        self.scopes.pop();
        if let Some(alt) = node.child_by_field_name("alternative") {
            self.walk(alt);
        }
    }

    fn walk_while_expression(&mut self, node: Node<'_>) {
        self.scopes.push(HashMap::new());
        if let Some(cond) = node.child_by_field_name("condition") {
            self.walk_condition(cond);
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.walk(body);
        }
        self.scopes.pop();
    }

    fn walk_condition(&mut self, cond: Node<'_>) {
        match cond.kind() {
            "let_condition" => {
                let value = cond.child_by_field_name("value");
                if let Some(expr) = value {
                    self.walk(expr);
                }
                if let Some(pat) = cond.child_by_field_name("pattern") {
                    self.bind_pattern(pat, value.and_then(|v| self.infer_expr_type(v)));
                }
            }
            "let_chain" => {
                let mut cursor = cond.walk();
                for child in cond.named_children(&mut cursor) {
                    self.walk_condition(child);
                }
            }
            _ => self.walk(cond),
        }
    }

    fn walk_match_arm(&mut self, node: Node<'_>) {
        // Resolve the scrutinee before entering the arm's binding scope.
        let ty = node
            .parent()
            .and_then(|body| body.parent())
            .and_then(|expr| expr.child_by_field_name("value"))
            .and_then(|value| self.infer_expr_type(value));
        self.scopes.push(HashMap::new());
        if let Some(pat) = node.child_by_field_name("pattern") {
            let guard = pat.child_by_field_name("condition");
            let guard_id = guard.map(|g| g.id());
            let mut cursor = pat.walk();
            for child in pat.named_children(&mut cursor) {
                if Some(child.id()) == guard_id {
                    continue;
                }
                self.bind_pattern(child, ty.clone());
            }
            if let Some(guard) = guard {
                self.walk_condition(guard);
            }
        }
        if let Some(value) = node.child_by_field_name("value") {
            self.walk(value);
        }
        self.scopes.pop();
    }

    fn walk_children(&mut self, node: Node<'_>) {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.walk(child);
        }
    }

    fn sequence_type(&self, mut node: Node<'_>) -> Option<LocalType> {
        while node.kind() == "reference_type" {
            node = node.child_by_field_name("type")?;
        }
        let element = match node.kind() {
            "array_type" => node.child_by_field_name("element")?,
            "generic_type"
                if text(self.src, node.child_by_field_name("type")?) == "Vec"
                    && self.types.unshadowed("Vec", node, self.path) =>
            {
                sole_argument(node.child_by_field_name("type_arguments")?, None)?
            }
            _ => return None,
        };
        let item = self.types.declaration(element, self.src, self.path)?;
        let collection = if node.kind() == "generic_type" {
            "Vec"
        } else {
            ""
        };
        Some(LocalType::Sequence { collection, item })
    }

    // Only direct standard iterators preserve the declared element type.
    // In particular, don't carry it through a preceding map or flat_map.
    fn iter_item(&self, value: Node<'_>) -> Option<LocalType> {
        let (source, adapter) = if value.kind() == "call_expression" {
            let func = value.child_by_field_name("function")?;
            let adapter = text(self.src, func.child_by_field_name("field")?);
            if !matches!(adapter, "iter" | "iter_mut" | "into_iter") {
                return None;
            }
            (func.child_by_field_name("value")?, Some(adapter))
        } else {
            (value, None)
        };
        let LocalType::Sequence { collection, item } = self.infer_expr_type(source)? else {
            return None;
        };
        // A trait method directly on Vec can win over slice autoderef.
        if let Some(name) = adapter
            && self
                .lookup
                .methods
                .contains_key(&(collection.to_owned(), name.to_owned()))
        {
            return None;
        }
        Some(self.declared(item))
    }

    fn result_type(&self, mut node: Node<'_>) -> Option<LocalType> {
        while node.kind() == "reference_type" {
            node = node.child_by_field_name("type")?;
        }
        if node.kind() != "generic_type" {
            return None;
        }
        match text(self.src, node.child_by_field_name("type")?) {
            "std::result::Result" | "core::result::Result" => {}
            "Result" if self.types.standard_wrapper("Result", node, self.path) => {}
            _ => return None,
        }
        let args = node.child_by_field_name("type_arguments")?;
        let mut cursor = args.walk();
        let mut items = args
            .named_children(&mut cursor)
            .filter(|n| !is_comment_kind(n.kind()));
        let ok = self.types.declaration(items.next()?, self.src, self.path);
        let err = self.types.declaration(items.next()?, self.src, self.path);
        (items.next().is_none() && (ok.is_some() || err.is_some()))
            .then_some(LocalType::Outcome { ok, err })
    }

    fn variant_payload(&self, variant: Node<'_>, ty: LocalType) -> Option<LocalType> {
        let name = text(self.src, variant);
        if variant.kind() == "identifier" && !self.types.unshadowed(name, variant, self.path) {
            return None;
        }
        let id = match (ty, name) {
            (
                LocalType::Optional(inner),
                "Some"
                | "Option::Some"
                | "std::option::Option::Some"
                | "core::option::Option::Some",
            ) => return Some(*inner),
            (
                LocalType::Outcome { ok, .. },
                "Ok" | "Result::Ok" | "std::result::Result::Ok" | "core::result::Result::Ok",
            ) => ok?,
            (
                LocalType::Outcome { err, .. },
                "Err" | "Result::Err" | "std::result::Result::Err" | "core::result::Result::Err",
            ) => err?,
            _ => return None,
        };
        Some(self.declared(id))
    }

    fn declared_type(&self, mut node: Node<'_>) -> Option<LocalType> {
        while node.kind() == "reference_type" {
            node = node.child_by_field_name("type")?;
        }
        if node.kind() == "primitive_type"
            && text(self.src, node) == "usize"
            && self.types.unshadowed("usize", node, self.path)
        {
            return Some(LocalType::Named("usize".to_owned()));
        }
        if let Some(result) = self.result_type(node) {
            return Some(result);
        }
        if let Some(ty) = self.sequence_type(node) {
            return Some(ty);
        }
        if node.kind() == "type_identifier"
            && let Some(id) = self.types.declaration(node, self.src, self.path)
        {
            // A bare annotation retains the existing cross-file ambiguity
            // rule. Qualified fields have separate declaration evidence.
            let symbol = &self.index.symbols[id];
            if self.lookup.type_defs.get(&symbol.name) != Some(&1) && symbol.path != self.path {
                return None;
            }
            return Some(self.declared(id));
        }
        let owner = self.impl_owner.as_deref();
        if node.kind() == "generic_type"
            && self.is_standard_option(node.child_by_field_name("type")?)
            && let Some(mut arg) = sole_argument(node.child_by_field_name("type_arguments")?, None)
        {
            while arg.kind() == "reference_type" {
                arg = arg.child_by_field_name("type")?;
            }
            if let Some(id) = self.types.declaration(arg, self.src, self.path) {
                let payload = self.declared(id);
                return Some(LocalType::Optional(Box::new(payload)));
            }
        }
        base_type_name(node, self.src, owner).map(LocalType::Named)
    }

    fn is_standard_option(&self, node: Node<'_>) -> bool {
        match text(self.src, node) {
            "std::option::Option" | "core::option::Option" => true,
            // A locally declared or imported Option may use a different payload.
            "Option" => self.types.standard_wrapper("Option", node, self.path),
            _ => false,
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
                .and_then(|ty| self.declared_type(ty));
            if let Some(pat) = child.child_by_field_name("pattern") {
                self.bind_pattern(pat, ty);
            }
        }
    }

    fn bind_pattern(&mut self, pat: Node<'_>, ty: Option<LocalType>) {
        match pat.kind() {
            "identifier" => {
                let name = text(self.src, pat);
                if !name.is_empty() && name != "_" {
                    self.insert_binding(name.to_owned(), ty);
                }
            }
            "mut_pattern" | "ref_pattern" | "reference_pattern" => {
                if let Some(inner) = pat
                    .named_children(&mut pat.walk())
                    .find(|n| !is_comment_kind(n.kind()) && n.kind() != "mutable_specifier")
                {
                    self.bind_pattern(inner, ty);
                }
            }
            "tuple_pattern" => {
                let Some(LocalType::Tuple(items)) = ty else {
                    return self.shadow_pattern_idents(pat);
                };
                // Wildcards consume positions even though they are unnamed nodes.
                let parts: Vec<_> = pat
                    .children(&mut pat.walk())
                    .filter(|n| (n.is_named() || n.kind() == "_") && !is_comment_kind(n.kind()))
                    .collect();
                if !pat.children(&mut pat.walk()).any(|n| n.kind() == ",")
                    || parts.len() != items.len()
                    || parts.iter().any(|n| n.kind() == "remaining_field_pattern")
                {
                    return self.shadow_pattern_idents(pat);
                }
                for (part, item) in parts.into_iter().zip(items) {
                    let ty = item
                        .filter(|name| self.lookup.type_defs.get(name) == Some(&1))
                        .map(LocalType::Named);
                    self.bind_pattern(part, ty);
                }
            }
            "tuple_struct_pattern" => {
                if let Some(variant) = pat.child_by_field_name("type")
                    && let Some(binding) = sole_argument(pat, Some(variant))
                    && let Some(inner) = ty.and_then(|ty| self.variant_payload(variant, ty))
                {
                    self.bind_pattern(binding, Some(inner));
                } else {
                    self.shadow_pattern_idents(pat);
                }
            }
            _ => self.shadow_pattern_idents(pat),
        }
    }

    fn shadow_pattern_idents(&mut self, pat: Node<'_>) {
        match pat.kind() {
            "identifier" | "shorthand_field_identifier" => {
                let name = text(self.src, pat);
                if !name.is_empty() && name != "_" {
                    self.insert_binding(name.to_owned(), None);
                }
            }
            "scoped_identifier" | "type_identifier" | "scoped_type_identifier" => {}
            "field_pattern" => {
                if let Some(inner) = pat.child_by_field_name("pattern") {
                    self.shadow_pattern_idents(inner);
                } else if let Some(name) = pat.child_by_field_name("name") {
                    self.shadow_pattern_idents(name);
                }
            }
            "captured_pattern" => {
                if let Some(name) = pat.child_by_field_name("name") {
                    self.shadow_pattern_idents(name);
                }
                if let Some(inner) = pat.child_by_field_name("pattern") {
                    self.shadow_pattern_idents(inner);
                }
            }
            "struct_pattern" | "tuple_struct_pattern" => {
                let type_id = pat.child_by_field_name("type").map(|n| n.id());
                let mut cursor = pat.walk();
                for child in pat.named_children(&mut cursor) {
                    if Some(child.id()) == type_id {
                        continue;
                    }
                    self.shadow_pattern_idents(child);
                }
            }
            _ => {
                let mut cursor = pat.walk();
                for child in pat.named_children(&mut cursor) {
                    self.shadow_pattern_idents(child);
                }
            }
        }
    }

    fn insert_binding(&mut self, name: String, ty: Option<LocalType>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, ty);
        }
    }

    fn lookup_var(&self, name: &str) -> Option<&LocalType> {
        for scope in self.scopes.iter().rev() {
            if let Some(entry) = scope.get(name) {
                return entry.as_ref();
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
        let unwrapped = unwrap_generic_function(func);
        if unwrapped.kind() == "field_expression" {
            self.try_resolve_method_call(unwrapped);
        }
        self.walk(func);
        let Some(args) = call.child_by_field_name("arguments") else {
            return;
        };
        let mut arg_index = 0usize;
        let mut cursor = args.walk();
        for arg in args.named_children(&mut cursor) {
            if is_comment_kind(arg.kind()) {
                continue;
            }
            if let Some(closure) = unwrap_closure_arg(arg) {
                let inferred = callee_name.as_deref().and_then(|name| {
                    self.catalog
                        .callback_params(callee_owner.as_deref(), name, arg_index)
                });
                let items = if arg_index == 0
                    && matches!(
                        callee_name.as_deref(),
                        Some("map" | "for_each" | "filter" | "filter_map" | "any" | "all" | "find")
                    ) {
                    unwrapped
                        .child_by_field_name("value")
                        .filter(|v| v.kind() == "call_expression")
                        .and_then(|v| self.iter_item(v))
                } else {
                    None
                };
                self.walk_closure(closure, inferred, items);
            } else {
                self.walk(arg);
            }
            arg_index += 1;
        }
    }

    fn callee_signature_key(&self, func: Node<'_>) -> (Option<String>, Option<String>) {
        match func.kind() {
            "field_expression" => {
                let owner = func
                    .child_by_field_name("value")
                    .and_then(|value| self.infer_expr_type(value))
                    .map(|ty| ty.base().to_owned());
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

    fn walk_closure(
        &mut self,
        closure: Node<'_>,
        inferred_params: Option<&[Option<String>]>,
        mut iterator_item: Option<LocalType>,
    ) {
        self.scopes.push(HashMap::new());
        if let Some(params) = closure.child_by_field_name("parameters") {
            let mut index = 0usize;
            let mut cursor = params.walk();
            for child in params.named_children(&mut cursor) {
                if is_comment_kind(child.kind()) {
                    continue;
                }
                let inferred = iterator_item.take().or_else(|| {
                    inferred_params
                        .and_then(|list| list.get(index))
                        .and_then(Clone::clone)
                        .map(LocalType::Named)
                });
                if child.kind() == "parameter" {
                    let ty = child
                        .child_by_field_name("type")
                        .and_then(|ty| self.declared_type(ty))
                        .or(inferred);
                    if let Some(pat) = child.child_by_field_name("pattern") {
                        self.bind_pattern(pat, ty);
                    }
                } else {
                    self.bind_pattern(child, inferred);
                }
                index += 1;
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
        let target = match &recv_type {
            LocalType::Declared(name, id) => self.types.paths.method(*id, method).or_else(|| {
                // Preserve unique trait and re-exported impls outside the module
                // table, but never accept an alias known to name another type.
                if self.lookup.type_defs.get(name) != Some(&1) {
                    return None;
                }
                self.lookup
                    .resolve(name, method, self.path, &self.index.symbols)
                    .filter(|&slot| self.types.paths.compatible_method(*id, slot))
            }),
            _ => self
                .lookup
                .resolve(recv_type.base(), method, self.path, &self.index.symbols),
        };
        let Some(target_index) = target else { return };
        // A dotted call cannot select an associated function without self.
        // Keep the site available for trait resolution by rust-analyzer.
        if self.types.receiverless(self.index, target_index) {
            return;
        }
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
        let file_id = u32::try_from(file_index).ok()?;
        if let Some(site) = file
            .model
            .sites
            .iter()
            .find(|site| site.ref_kind == REF_CALL && site.start <= start && start < site.end)
            && site.origin != NONE
            && let Some(caller) = self.index.symbol_position(file_id, site.origin)
            && self
                .index
                .symbols
                .get(caller)
                .is_some_and(Symbol::is_function)
        {
            return Some(caller);
        }
        // When no call site identifies the caller, locate the tightest enclosing function.
        let mut best: Option<(u32, usize)> = None;
        for (packed_idx, packed) in file.model.symbols.iter().enumerate() {
            if start < packed.span_start || start >= packed.span_end {
                continue;
            }
            let Ok(packed_id) = u32::try_from(packed_idx) else {
                continue;
            };
            let Some(caller) = self.index.symbol_position(file_id, packed_id) else {
                continue;
            };
            if !self
                .index
                .symbols
                .get(caller)
                .is_some_and(Symbol::is_function)
            {
                continue;
            }
            let width = packed.span_end.saturating_sub(packed.span_start);
            if best.is_none_or(|(best_width, _)| width < best_width) {
                best = Some((width, caller));
            }
        }
        best.map(|(_, caller)| caller)
    }

    fn declared(&self, id: usize) -> LocalType {
        LocalType::Declared(self.index.symbols[id].name.clone(), id)
    }

    fn indexed_item(&self, expr: Node<'_>) -> Option<LocalType> {
        let mut cursor = expr.walk();
        let mut children = expr
            .named_children(&mut cursor)
            .filter(|n| !is_comment_kind(n.kind()));
        let source = children.next()?;
        let index = children.next()?;
        // A range returns a subslice. An unknown binding might also be a range.
        if index.kind() != "integer_literal"
            && !(index.kind() == "identifier"
                && matches!(self.lookup_var(text(self.src, index)), Some(LocalType::Named(name)) if name == "usize"))
        {
            return None;
        }
        let LocalType::Sequence { item, .. } = self.infer_expr_type(source)? else {
            return None;
        };
        Some(self.declared(item))
    }

    fn infer_expr_type(&self, expr: Node<'_>) -> Option<LocalType> {
        match expr.kind() {
            "self" => self.impl_owner.clone().map(LocalType::Named),
            "identifier" => self.lookup_var(text(self.src, expr)).cloned(),
            "call_expression" => {
                let func = unwrap_generic_function(expr.child_by_field_name("function")?);
                if matches!(func.kind(), "identifier" | "scoped_identifier") {
                    if func.kind() == "identifier"
                        && self
                            .scopes
                            .iter()
                            .any(|scope| scope.contains_key(text(self.src, func)))
                    {
                        return None;
                    }
                    let name = func.child_by_field_name("name").unwrap_or(func);
                    let start = u32::try_from(name.start_byte()).ok()?;
                    let result = self.factories.get(&(self.path, start))?;
                    if let LocalType::Named(owner) | LocalType::Declared(owner, _) = result
                        && self.lookup.type_defs.get(owner) != Some(&1)
                    {
                        return None;
                    }
                    return Some(result.clone());
                }
                let method = text(self.src, func.child_by_field_name("field")?);
                let receiver = self.infer_expr_type(func.child_by_field_name("value")?)?;
                match receiver {
                    LocalType::Optional(_) if method == "filter" => Some(receiver),
                    LocalType::Declared(_, id) => self
                        .types
                        .method_result(self.index, id, method)
                        .map(|ty| self.declared(ty)),
                    _ => None,
                }
            }
            "index_expression" => self.indexed_item(expr),
            "try_expression" => match self.infer_expr_type(first_named_child(expr)?)? {
                LocalType::Optional(inner) => Some(*inner),
                LocalType::Outcome { ok: Some(id), .. } => Some(self.declared(id)),
                _ => None,
            },
            "field_expression" => {
                let base = self.infer_expr_type(expr.child_by_field_name("value")?)?;
                let field = text(self.src, expr.child_by_field_name("field")?);
                if self.lookup.type_defs.get(base.base()) == Some(&1)
                    && let Some((id, optional)) =
                        self.types.paths.receiver_field(base.base(), field)
                {
                    // Keep the declaration even when an impl uses an alias.
                    let payload = self.declared(id);
                    return Some(if optional {
                        LocalType::Optional(Box::new(payload))
                    } else {
                        payload
                    });
                }
                self.catalog
                    .field_type(base.base(), field)
                    .map(|name| LocalType::Named(name.to_owned()))
            }
            "reference_expression" => self.infer_expr_type(expr.child_by_field_name("value")?),
            "parenthesized_expression" => self.infer_expr_type(first_named_child(expr)?),
            "struct_expression" => {
                let name = expr.child_by_field_name("name")?;
                base_type_name(name, self.src, self.impl_owner.as_deref()).map(LocalType::Named)
            }
            _ => None,
        }
    }
}

fn unwrap_generic_function(mut node: Node<'_>) -> Node<'_> {
    while node.kind() == "generic_function" {
        let Some(inner) = node.child_by_field_name("function") else {
            break;
        };
        node = inner;
    }
    node
}

fn unwrap_closure_arg(mut arg: Node<'_>) -> Option<Node<'_>> {
    loop {
        match arg.kind() {
            "closure_expression" => return Some(arg),
            "reference_expression" => arg = arg.child_by_field_name("value")?,
            "parenthesized_expression" => arg = first_named_child(arg)?,
            _ => return None,
        }
    }
}

fn impl_owner_name(impl_node: Node<'_>, src: &str) -> Option<String> {
    let ty = impl_node.child_by_field_name("type")?;
    base_type_name(ty, src, None)
}

fn base_type_name(node: Node<'_>, src: &str, impl_owner: Option<&str>) -> Option<String> {
    match node.kind() {
        "type_identifier" => {
            let name = text(src, node);
            if name == "Self" {
                return impl_owner.map(str::to_owned);
            }
            (!name.is_empty()).then(|| name.to_owned())
        }
        "scoped_type_identifier" => {
            let name = node.child_by_field_name("name").map(|n| text(src, n))?;
            (!name.is_empty()).then(|| name.to_owned())
        }
        "generic_type" | "generic_type_with_turbofish" | "reference_type" => {
            base_type_name(node.child_by_field_name("type")?, src, impl_owner)
        }
        "parenthesized_type" => base_type_name(first_named_child(node)?, src, impl_owner),
        _ => None,
    }
}

fn is_comment_kind(kind: &str) -> bool {
    matches!(kind, "line_comment" | "block_comment")
}

fn sole_argument<'a>(node: Node<'a>, constructor: Option<Node<'a>>) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    let mut args = node
        .named_children(&mut cursor)
        .filter(|child| Some(*child) != constructor && !is_comment_kind(child.kind()));
    let arg = args.next()?;
    args.next().is_none().then_some(arg)
}

fn first_named_child(node: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .find(|child| !is_comment_kind(child.kind()))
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

pub(super) fn type_key(label: &str) -> &str {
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

#[cfg(test)]
mod tests {
    use super::TypeCatalog;
    use super::parent_type_key;
    use super::type_key;

    #[test]
    fn type_catalog_rejects_conflicting_fields_and_callbacks() {
        let mut catalog = TypeCatalog::default();
        catalog.insert_field(
            "Holder".to_owned(),
            "item".to_owned(),
            "NavState".to_owned(),
        );
        // Duplicate identical entry stays unique.
        catalog.insert_field(
            "Holder".to_owned(),
            "item".to_owned(),
            "NavState".to_owned(),
        );
        assert_eq!(catalog.field_type("Holder", "item"), Some("NavState"));
        // Conflicting type marks the field ambiguous.
        catalog.insert_field("Holder".to_owned(), "item".to_owned(), "Other".to_owned());
        assert_eq!(catalog.field_type("Holder", "item"), None);

        let nav_param = vec![Some("NavState".to_owned())];
        let other_param = vec![Some("Other".to_owned())];
        catalog.insert_callback(None, "with_nav".to_owned(), 0, nav_param.clone());
        catalog.insert_callback(None, "with_nav".to_owned(), 0, nav_param.clone());
        assert_eq!(
            catalog.callback_params(None, "with_nav", 0),
            Some(nav_param.as_slice())
        );
        // Module-qualified lowercase path falls back to free function.
        assert_eq!(
            catalog.callback_params(Some("helpers"), "with_nav", 0),
            Some(nav_param.as_slice())
        );
        // Uppercase type owner does NOT fall back to an unrelated free function.
        assert_eq!(
            catalog.callback_params(Some("UnrelatedType"), "with_nav", 0),
            None
        );

        // Conflicting signature marks the callback ambiguous.
        catalog.insert_callback(None, "with_nav".to_owned(), 0, other_param);
        assert_eq!(catalog.callback_params(None, "with_nav", 0), None);
        assert_eq!(
            catalog.callback_params(Some("helpers"), "with_nav", 0),
            None
        );
    }

    #[test]
    fn type_key_and_parent_type_key_strip_traits_refs_lifetimes_and_generics() {
        assert_eq!(
            type_key("Trait for &'a mut crate::ui::NavState<'_>"),
            "NavState"
        );
        assert_eq!(type_key("*const dyn super::Runner<T>"), "Runner");
        assert_eq!(
            parent_type_key(
                "reviewable://worktree/src/a.rs#sym/impl:Display%20for%20crate::NavState@b10/fn:fmt@b30"
            )
            .as_deref(),
            Some("NavState")
        );
        assert_eq!(
            parent_type_key("reviewable://worktree/src/a.rs#sym/fn:free_fn@b0"),
            None
        );
    }
}
