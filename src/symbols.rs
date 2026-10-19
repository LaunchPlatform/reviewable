//! Name index of definitions in the working tree.
//!
//! Resolution is textual. It is not a typechecker.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use tree_sitter::Node;
use tree_sitter::Parser;

use crate::git::skip_dir;

pub const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_FILES: usize = 1_500;
const MAX_SYMBOLS_PER_FILE: usize = 2_000;
const MAX_BODY: usize = 8 * 1024;
const MAX_DIRECT: usize = 8;
const MAX_GRAND: usize = 3;
const MAX_CHAINS: usize = 16;
const MAX_BODY_CHECKS: usize = 8_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lang {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: String,
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub signature_end_line: u32,
    pub signature: String,
    pub enclosing: Option<String>,
    pub body: String,
}

#[derive(Clone, Debug)]
pub struct CallSite {
    pub name: String,
    pub path: String,
    pub line: u32,
}

#[derive(Clone, Debug)]
pub struct CallPath {
    pub target: String,
    pub chains: Vec<Vec<CallSite>>,
    pub truncated: bool,
    pub definitions: usize,
}

#[derive(Debug, Default)]
pub struct SymbolIndex {
    pub symbols: Vec<Symbol>,
    by_name: HashMap<String, Vec<usize>>,
    pub files_indexed: usize,
    pub files_skipped: usize,
    pub truncated: bool,
}

pub struct Resolved<'a> {
    pub best: &'a Symbol,
    pub alternatives: Vec<&'a Symbol>,
}

impl SymbolIndex {
    pub fn resolve<'a>(&'a self, name: &str, from_file: &str) -> Option<Resolved<'a>> {
        self.resolve_at(name, from_file, None)
    }

    /// Nearest enclosing binding, then the same file, then another file.
    pub fn resolve_at<'a>(
        &'a self,
        name: &str,
        from_file: &str,
        line: Option<u32>,
    ) -> Option<Resolved<'a>> {
        let hits = self.by_name.get(name)?;
        if hits.is_empty() {
            return None;
        }
        let mut ranked: Vec<&Symbol> = hits.iter().map(|index| &self.symbols[*index]).collect();
        ranked.sort_by_key(|symbol| rank_at(symbol, from_file, line));
        let best = ranked[0];
        let alternatives = ranked.into_iter().skip(1).take(8).collect();
        Some(Resolved { best, alternatives })
    }

    /// Hover toolbar names: indexed definitions, not local bindings.
    pub fn toolbar_target(&self, name: &str, from_file: &str, line: Option<u32>) -> bool {
        self.resolve_at(name, from_file, line)
            .is_some_and(|resolved| resolved.best.kind != BINDING)
    }

    pub fn enclosing_function(&self, path: &str, line: u32) -> Option<&Symbol> {
        self.symbols
            .iter()
            .filter(|symbol| {
                symbol.path == path
                    && symbol.kind == "function"
                    && symbol.start_line <= line
                    && line <= symbol.end_line
            })
            .min_by_key(|symbol| symbol.end_line.saturating_sub(symbol.start_line))
    }

    /// Callers whose body text contains `name(`, plus one more hop when it is cheap.
    pub fn textual_call_path(&self, name: &str) -> CallPath {
        let definitions = self.by_name.get(name).map(Vec::len).unwrap_or(0);
        let target = self.resolve(name, "").map(|resolved| CallSite {
            name: name.to_owned(),
            path: resolved.best.path.clone(),
            line: resolved.best.start_line,
        });
        let mut budget = MAX_BODY_CHECKS;
        let mut truncated = false;
        let direct = callers_of(self, name, &mut budget, &mut truncated, MAX_DIRECT);
        let mut chains = Vec::new();
        for caller in &direct {
            if chains.len() >= MAX_CHAINS {
                truncated = true;
                break;
            }
            let grands = callers_of(self, &caller.name, &mut budget, &mut truncated, MAX_GRAND);
            if grands.is_empty() {
                chains.push(chain(caller, &[], target.as_ref()));
            } else {
                for grand in grands {
                    if chains.len() >= MAX_CHAINS {
                        truncated = true;
                        break;
                    }
                    if grand.path == caller.path && grand.start_line == caller.start_line {
                        continue;
                    }
                    chains.push(chain(caller, &[grand], target.as_ref()));
                }
            }
        }
        CallPath {
            target: name.to_owned(),
            chains,
            truncated,
            definitions,
        }
    }

    fn rebuild(&mut self) {
        self.by_name.clear();
        for (index, symbol) in self.symbols.iter().enumerate() {
            self.by_name
                .entry(symbol.name.clone())
                .or_default()
                .push(index);
        }
    }
}

pub fn index_repo(root: &Path) -> SymbolIndex {
    let mut index = SymbolIndex::default();
    let mut files = Vec::new();
    collect_files(root, &mut files, &mut index);
    files.sort();
    let mut parser = Parser::new();
    let mut current: Option<Lang> = None;
    for path in files {
        let Some(lang) = language_of(&path) else {
            continue;
        };
        if current != Some(lang) {
            let language = language(lang);
            if parser.set_language(&language).is_err() {
                index.files_skipped += 1;
                current = None;
                continue;
            }
            current = Some(lang);
        }
        index_file(root, &path, &mut parser, &mut index);
    }
    index.rebuild();
    index
}

pub fn mentions_call(body: &str, name: &str) -> bool {
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
    {
        return false;
    }
    let bytes = body.as_bytes();
    let needle = name.as_bytes();
    if needle.len() > bytes.len() {
        return false;
    }
    let mut index = 0;
    while index + needle.len() <= bytes.len() {
        if &bytes[index..index + needle.len()] == needle {
            let before_ok = index == 0 || !is_ident_byte(bytes[index - 1]);
            if before_ok && followed_by_call(bytes, index + needle.len()) {
                return true;
            }
        }
        index += 1;
    }
    false
}

/// One call of `callee` inside a function body. The text is the call
/// (`self.show_cursor(`, `Type::show_cursor(`), not the callee's definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocatedCall {
    pub path: String,
    pub line: u32,
    pub start_col: usize,
    pub end_col: usize,
    pub text: String,
    pub callee: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CallSiteSpan {
    line: u32,
    start_col: usize,
    end_col: usize,
    text: String,
}

/// Calls of `callee` inside `symbol`, in source order.
pub fn call_sites_in(symbol: &Symbol, callee: &str) -> Vec<LocatedCall> {
    call_site_spans(&symbol.body, callee)
        .into_iter()
        .map(|span| LocatedCall {
            path: symbol.path.clone(),
            line: symbol.signature_end_line.saturating_add(span.line),
            start_col: span.start_col,
            end_col: span.end_col,
            text: span.text,
            callee: callee.to_owned(),
        })
        .collect()
}

/// `from_id` is the caller node and `to_id` is the callee node (`path:line:name`).
pub fn sites_for_edge(index: &SymbolIndex, from_id: &str, to_id: &str) -> Vec<LocatedCall> {
    let Some((path, line, _)) = parse_node_id(from_id) else {
        return Vec::new();
    };
    let Some((_, _, callee)) = parse_node_id(to_id) else {
        return Vec::new();
    };
    let Some(symbol) = index.symbols.iter().find(|symbol| {
        symbol.path == path && symbol.start_line == line && symbol.kind == "function"
    }) else {
        return Vec::new();
    };
    call_sites_in(symbol, callee)
}

fn parse_node_id(id: &str) -> Option<(&str, u32, &str)> {
    let (rest, name) = id.rsplit_once(':')?;
    let (path, line) = rest.rsplit_once(':')?;
    let line = line.parse().ok()?;
    if path.is_empty() || name.is_empty() {
        return None;
    }
    Some((path, line, name))
}

fn call_site_spans(body: &str, callee: &str) -> Vec<CallSiteSpan> {
    if callee.is_empty()
        || !callee
            .chars()
            .all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
    {
        return Vec::new();
    }
    let bytes = body.as_bytes();
    let needle = callee.as_bytes();
    if needle.len() > bytes.len() {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let mut index = 0;
    while index + needle.len() <= bytes.len() {
        if &bytes[index..index + needle.len()] == needle {
            let before_ok = index == 0 || !is_ident_byte(bytes[index - 1]);
            if before_ok && followed_by_call(bytes, index + needle.len()) {
                let start = qualifier_start(bytes, index);
                let end = call_paren_end(bytes, index + needle.len());
                if let Some(span) = span_on_callee_line(body, start, end, index) {
                    spans.push(span);
                }
                index += needle.len();
                continue;
            }
        }
        index += 1;
    }
    spans
}

fn qualifier_start(bytes: &[u8], name_start: usize) -> usize {
    let mut start = name_start;
    loop {
        let mut cursor = start;
        while cursor > 0 && bytes[cursor - 1].is_ascii_whitespace() && bytes[cursor - 1] != b'\n' {
            cursor -= 1;
        }
        if cursor >= 2 && &bytes[cursor - 2..cursor] == b"::" {
            cursor -= 2;
        } else if cursor >= 1 && bytes[cursor - 1] == b'.' {
            cursor -= 1;
        } else {
            break;
        }
        while cursor > 0 && bytes[cursor - 1].is_ascii_whitespace() && bytes[cursor - 1] != b'\n' {
            cursor -= 1;
        }
        let ident_end = cursor;
        while cursor > 0 && is_ident_byte(bytes[cursor - 1]) {
            cursor -= 1;
        }
        if cursor == ident_end {
            break;
        }
        start = cursor;
    }
    start
}

fn call_paren_end(bytes: &[u8], mut index: usize) -> usize {
    let mut spaces = 0;
    while index < bytes.len()
        && bytes[index].is_ascii_whitespace()
        && bytes[index] != b'\n'
        && spaces < 16
    {
        index += 1;
        spaces += 1;
    }
    if index < bytes.len() && bytes[index] == b'(' {
        index + 1
    } else {
        index
    }
}

fn span_on_callee_line(
    body: &str,
    start: usize,
    end: usize,
    name_at: usize,
) -> Option<CallSiteSpan> {
    let (line, line_start) = line_at_byte(body, name_at)?;
    let line_end = next_line_byte(body, line_start);
    let start = start.max(line_start).min(line_end);
    let end = end.max(start).min(line_end);
    if !body.is_char_boundary(start)
        || !body.is_char_boundary(end)
        || !body.is_char_boundary(line_start)
    {
        return None;
    }
    Some(CallSiteSpan {
        line,
        start_col: body[line_start..start].chars().count(),
        end_col: body[line_start..end].chars().count(),
        text: body[start..end].to_owned(),
    })
}

fn line_at_byte(text: &str, byte: usize) -> Option<(u32, usize)> {
    if byte > text.len() {
        return None;
    }
    let mut line = 0u32;
    let mut start = 0usize;
    for (index, ch) in text.char_indices() {
        if index >= byte {
            break;
        }
        if ch == '\n' {
            line = line.saturating_add(1);
            start = index + 1;
        }
    }
    Some((line, start))
}

fn next_line_byte(text: &str, line_start: usize) -> usize {
    text[line_start..]
        .find('\n')
        .map(|index| line_start + index)
        .unwrap_or(text.len())
}

fn chain(caller: &Symbol, grands: &[&Symbol], target: Option<&CallSite>) -> Vec<CallSite> {
    let mut sites = Vec::new();
    for grand in grands {
        sites.push(site_of(grand));
    }
    sites.push(site_of(caller));
    if let Some(target) = target {
        sites.push(target.clone());
    }
    sites
}

fn site_of(symbol: &Symbol) -> CallSite {
    CallSite {
        name: symbol.name.clone(),
        path: symbol.path.clone(),
        line: symbol.start_line,
    }
}

fn callers_of<'a>(
    index: &'a SymbolIndex,
    name: &str,
    budget: &mut usize,
    truncated: &mut bool,
    limit: usize,
) -> Vec<&'a Symbol> {
    let mut found = Vec::new();
    for symbol in &index.symbols {
        if *budget == 0 {
            *truncated = true;
            break;
        }
        if symbol.kind != "function" || symbol.name == name || symbol.body.is_empty() {
            continue;
        }
        *budget = budget.saturating_sub(1);
        if mentions_call(&symbol.body, name) {
            found.push(symbol);
            if found.len() >= limit {
                break;
            }
        }
    }
    found
}

fn collect_files(dir: &Path, files: &mut Vec<std::path::PathBuf>, index: &mut SymbolIndex) {
    if files.len() >= MAX_FILES {
        index.truncated = true;
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries {
        if files.len() >= MAX_FILES {
            index.truncated = true;
            return;
        }
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if meta.is_dir() {
            if !skip_dir(name) {
                collect_files(&path, files, index);
            }
        } else if meta.is_file() && language_of(&path).is_some() {
            files.push(path);
        }
    }
}

fn index_file(root: &Path, path: &Path, parser: &mut Parser, index: &mut SymbolIndex) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        index.files_skipped += 1;
        return;
    };
    if meta.len() > MAX_FILE_BYTES {
        index.files_skipped += 1;
        return;
    }
    let Ok(bytes) = fs::read(path) else {
        index.files_skipped += 1;
        return;
    };
    if bytes.len() as u64 > MAX_FILE_BYTES || bytes.contains(&0) {
        index.files_skipped += 1;
        return;
    }
    let src = match String::from_utf8(bytes) {
        Ok(src) => src,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    };
    let Some(tree) = parser.parse(&src, None) else {
        index.files_skipped += 1;
        return;
    };
    let rel = rel_slash(root, path).unwrap_or_else(|| path.display().to_string());
    let before = index.symbols.len();
    let root_node = tree.root_node();
    let capped = walk(
        root_node,
        &src,
        &rel,
        &mut index.symbols,
        None,
        0,
        Scope {
            in_function: false,
            end: line_no(root_node.end_position().row),
            file_base: before,
        },
    );
    if index.symbols.len() - before > MAX_SYMBOLS_PER_FILE {
        index.symbols.truncate(before + MAX_SYMBOLS_PER_FILE);
        index.truncated = true;
    }
    if capped {
        index.truncated = true;
    }
    index.files_indexed += 1;
}

#[derive(Clone, Copy)]
struct Scope {
    in_function: bool,
    end: u32,
    /// Length of the index before this file. The cap counts symbols in the file, not the repo.
    file_base: usize,
}

const BINDING: &str = "binding";

/// `true` when this file hit the symbol cap and later nodes were left unread.
fn walk(
    node: Node<'_>,
    src: &str,
    path: &str,
    out: &mut Vec<Symbol>,
    enclosing: Option<&str>,
    depth: usize,
    scope: Scope,
) -> bool {
    if depth > 64 {
        return false;
    }
    if out.len().saturating_sub(scope.file_base) >= MAX_SYMBOLS_PER_FILE {
        return true;
    }
    let mut child_scope = scope;
    if is_function_scope(node.kind()) {
        child_scope.in_function = true;
        child_scope.end = line_no(node.end_position().row);
    }
    if child_scope.in_function && matches!(node.kind(), "block" | "statement_block") {
        child_scope.end = line_no(node.end_position().row);
    }
    if is_loop(node.kind()) {
        child_scope.end = line_no(node.end_position().row);
    }
    harvest_bindings(node, src, path, out, enclosing, child_scope);
    if node.kind() == "variable_declarator"
        && is_function_value(node)
        && let Some(name) = name_from(node, src)
    {
        push_symbol(
            node,
            src,
            path,
            out,
            enclosing,
            Defn {
                name: &name,
                kind: "function",
                scope_end: None,
            },
        );
        return walk_children(node, src, path, out, Some(&name), depth, child_scope);
    }
    if let Some(kind) = classify(node.kind())
        && let Some(name) = name_from(node, src)
    {
        let (kind, end) = if kind == "const" && child_scope.in_function {
            (BINDING, Some(child_scope.end))
        } else {
            (kind, None)
        };
        push_symbol(
            node,
            src,
            path,
            out,
            enclosing,
            Defn {
                name: &name,
                kind,
                scope_end: end,
            },
        );
        let next = if opens_scope(kind) {
            Some(name.as_str())
        } else {
            enclosing
        };
        return walk_children(node, src, path, out, next, depth, child_scope);
    }
    walk_children(node, src, path, out, enclosing, depth, child_scope)
}

fn walk_children(
    node: Node<'_>,
    src: &str,
    path: &str,
    out: &mut Vec<Symbol>,
    enclosing: Option<&str>,
    depth: usize,
    scope: Scope,
) -> bool {
    let count = node.child_count();
    for child_index in 0..count {
        if let Some(child) = node.child(child_index)
            && walk(child, src, path, out, enclosing, depth + 1, scope)
        {
            return true;
        }
    }
    false
}

struct Defn<'a> {
    name: &'a str,
    kind: &'a str,
    scope_end: Option<u32>,
}

fn push_symbol(
    node: Node<'_>,
    src: &str,
    path: &str,
    out: &mut Vec<Symbol>,
    enclosing: Option<&str>,
    defn: Defn<'_>,
) {
    let (signature, signature_end_line) = signature_of(node, src);
    let body = if defn.kind == "function" {
        body_snippet(node, src)
    } else {
        String::new()
    };
    let start_line = line_no(node.start_position().row);
    let end_line = defn
        .scope_end
        .map(|end| end.max(start_line))
        .unwrap_or_else(|| line_no(node.end_position().row));
    out.push(Symbol {
        name: defn.name.to_owned(),
        kind: defn.kind.to_owned(),
        path: path.to_owned(),
        start_line,
        end_line,
        signature_end_line,
        signature,
        enclosing: enclosing.map(ToOwned::to_owned),
        body,
    });
}

fn signature_of(node: Node<'_>, src: &str) -> (String, u32) {
    let start = node.start_byte().min(src.len());
    let end = node
        .child_by_field_name("body")
        .map(|body| body.start_byte())
        .unwrap_or(node.end_byte())
        .min(src.len())
        .max(start);
    let mut signature = String::new();
    for (index, line) in src[start..end].lines().take(3).enumerate() {
        if index > 0 {
            signature.push(' ');
        }
        signature.push_str(line.trim());
        if signature.len() > 160 {
            break;
        }
    }
    if signature.len() > 160 {
        signature.truncate(160);
    }
    let start_line = line_no(node.start_position().row);
    let signature_end_line = match node.child_by_field_name("body") {
        Some(body) => line_no(body.start_position().row).max(start_line),
        None => line_no(node.end_position().row).max(start_line),
    };
    (signature, signature_end_line)
}

fn body_snippet(node: Node<'_>, src: &str) -> String {
    let Some(body) = node.child_by_field_name("body") else {
        return String::new();
    };
    let start = body.start_byte().min(src.len());
    let end = body.end_byte().min(src.len()).max(start);
    let mut text = src[start..end].to_owned();
    if text.len() > MAX_BODY {
        text.truncate(MAX_BODY);
    }
    text
}

fn name_from(node: Node<'_>, src: &str) -> Option<String> {
    let name_node = if node.kind() == "impl_item" {
        node.child_by_field_name("type")
            .or_else(|| node.child_by_field_name("name"))
    } else {
        node.child_by_field_name("name")
    }?;
    let text = name_node.utf8_text(src.as_bytes()).ok()?;
    leading_ident(text)
}

fn leading_ident(text: &str) -> Option<String> {
    let mut chars = text.trim().chars();
    let first = chars.next()?;
    if first != '_' && !first.is_ascii_alphabetic() {
        return None;
    }
    let mut name = String::new();
    name.push(first);
    for ch in chars {
        if ch == '_' || ch.is_ascii_alphanumeric() {
            name.push(ch);
        } else {
            break;
        }
    }
    Some(name)
}

fn classify(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "function_item"
        | "function_signature_item"
        | "function_definition"
        | "function_declaration"
        | "generator_function_declaration"
        | "method_definition"
        | "method_signature" => "function",
        "struct_item" => "struct",
        "enum_item" | "enum_declaration" => "enum",
        "union_item" => "union",
        "class_definition" | "class_declaration" | "abstract_class_declaration" => "class",
        "trait_item" => "trait",
        "type_item" | "type_alias_declaration" => "type",
        "interface_declaration" => "interface",
        "impl_item" => "impl",
        "mod_item" | "internal_module" | "module" => "module",
        "const_item" => "const",
        "macro_definition" => "macro",
        _ => return None,
    })
}

fn opens_scope(kind: &str) -> bool {
    matches!(
        kind,
        "function"
            | "class"
            | "impl"
            | "trait"
            | "struct"
            | "enum"
            | "interface"
            | "module"
            | "union"
    )
}

fn is_function_value(node: Node<'_>) -> bool {
    let Some(value) = node.child_by_field_name("value") else {
        return false;
    };
    matches!(
        value.kind(),
        "arrow_function" | "function" | "function_expression" | "generator_function"
    )
}

fn language_of(path: &Path) -> Option<Lang> {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("rs") => Some(Lang::Rust),
        Some("py") => Some(Lang::Python),
        Some("js" | "mjs" | "cjs" | "jsx") => Some(Lang::JavaScript),
        Some("ts") => Some(Lang::TypeScript),
        Some("tsx") => Some(Lang::Tsx),
        _ => None,
    }
}

fn language(lang: Lang) -> tree_sitter::Language {
    match lang {
        Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
        Lang::Python => tree_sitter_python::LANGUAGE.into(),
        Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
    }
}

fn is_function_scope(kind: &str) -> bool {
    matches!(
        kind,
        "function_item"
            | "function_signature_item"
            | "function_definition"
            | "function_declaration"
            | "generator_function_declaration"
            | "method_definition"
            | "method_signature"
            | "arrow_function"
            | "function"
            | "generator_function"
            | "closure_expression"
            | "lambda"
    )
}

fn is_loop(kind: &str) -> bool {
    matches!(
        kind,
        "for_expression" | "for_statement" | "for_in_statement"
    )
}

fn harvest_bindings(
    node: Node<'_>,
    src: &str,
    path: &str,
    out: &mut Vec<Symbol>,
    enclosing: Option<&str>,
    scope: Scope,
) {
    if node.kind() == "variable_declarator" && is_function_value(node) {
        return;
    }
    let Some((kind, end)) = binding_span(node, scope) else {
        return;
    };
    for name in binding_names(node, src) {
        if name == "self" || name == "cls" || name == "_" {
            continue;
        }
        push_symbol(
            node,
            src,
            path,
            out,
            enclosing,
            Defn {
                name: &name,
                kind,
                scope_end: Some(end),
            },
        );
    }
}

fn binding_span(node: Node<'_>, scope: Scope) -> Option<(&'static str, u32)> {
    let loop_end = line_no(node.end_position().row);
    match node.kind() {
        "let_declaration" | "parameters" | "formal_parameters" | "lambda_parameters"
        | "closure_parameters" => Some((BINDING, scope.end)),
        "assignment" | "annotated_assignment" => Some((BINDING, scope.end)),
        "for_expression" | "for_statement" | "for_in_statement" => Some((BINDING, loop_end)),
        "variable_declarator" => {
            if scope.in_function || declarator_in_loop(node) || !declarator_is_const(node) {
                Some((BINDING, scope.end))
            } else {
                Some(("const", line_no(node.end_position().row)))
            }
        }
        "arrow_function" => Some((BINDING, loop_end)),
        _ => None,
    }
}

fn declarator_is_const(node: Node<'_>) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    (0..parent.child_count()).any(|index| {
        parent
            .child(index)
            .is_some_and(|child| !child.is_named() && child.kind() == "const")
    })
}

fn declarator_in_loop(node: Node<'_>) -> bool {
    let mut current = node;
    for _ in 0..4 {
        let Some(parent) = current.parent() else {
            return false;
        };
        if is_loop(parent.kind()) {
            return true;
        }
        current = parent;
    }
    false
}

fn binding_names(node: Node<'_>, src: &str) -> Vec<String> {
    let mut names = Vec::new();
    match node.kind() {
        "let_declaration" | "parameter" | "for_expression" => {
            if let Some(pattern) = node.child_by_field_name("pattern") {
                collect_names(pattern, src, &mut names);
            }
        }
        "for_statement" | "assignment" | "annotated_assignment" => {
            if let Some(left) = node.child_by_field_name("left")
                && !matches!(left.kind(), "attribute" | "subscript")
            {
                collect_names(left, src, &mut names);
            }
        }
        "for_in_statement" => {
            if let Some(left) = node.child_by_field_name("left")
                && !matches!(left.kind(), "lexical_declaration" | "variable_declaration")
            {
                collect_names(left, src, &mut names);
            }
        }
        "variable_declarator" | "required_parameter" | "optional_parameter" | "rest_parameter" => {
            if let Some(name) = node
                .child_by_field_name("name")
                .or_else(|| node.child_by_field_name("pattern"))
            {
                collect_names(name, src, &mut names);
            }
        }
        "arrow_function" => {
            if let Some(parameter) = node.child_by_field_name("parameter") {
                collect_names(parameter, src, &mut names);
            }
        }
        "parameters" | "formal_parameters" | "lambda_parameters" | "closure_parameters" => {
            let count = node.named_child_count();
            for index in 0..count {
                let Ok(index) = u32::try_from(index) else {
                    break;
                };
                let Some(child) = node.named_child(index) else {
                    continue;
                };
                if child.kind() == "identifier" {
                    push_ident(child, src, &mut names);
                } else if let Some(name) = child
                    .child_by_field_name("name")
                    .or_else(|| child.child_by_field_name("pattern"))
                {
                    collect_names(name, src, &mut names);
                } else if let Some(ident) = first_identifier(child) {
                    push_ident(ident, src, &mut names);
                }
            }
        }
        "typed_parameter" | "default_parameter" | "typed_default_parameter" => {
            if let Some(ident) = first_identifier(node) {
                push_ident(ident, src, &mut names);
            }
        }
        _ => {}
    }
    names
}

fn first_identifier<'a>(node: Node<'a>) -> Option<Node<'a>> {
    let count = node.named_child_count();
    for index in 0..count {
        let Ok(index) = u32::try_from(index) else {
            break;
        };
        if let Some(child) = node.named_child(index)
            && child.kind() == "identifier"
        {
            return Some(child);
        }
    }
    None
}

fn collect_names(node: Node<'_>, src: &str, out: &mut Vec<String>) {
    match node.kind() {
        "identifier"
        | "shorthand_field_identifier"
        | "shorthand_property_identifier"
        | "shorthand_property_identifier_pattern" => push_ident(node, src, out),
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
        | "type" => {}
        "field_pattern" => {
            if let Some(pattern) = node.child_by_field_name("pattern") {
                collect_names(pattern, src, out);
            } else if let Some(name) = node.child_by_field_name("name") {
                collect_names(name, src, out);
            }
        }
        _ => {
            let count = node.child_count();
            for index in 0..count {
                if let Some(child) = node.child(index) {
                    collect_names(child, src, out);
                }
            }
        }
    }
}

fn push_ident(node: Node<'_>, src: &str, out: &mut Vec<String>) {
    let Ok(text) = node.utf8_text(src.as_bytes()) else {
        return;
    };
    let Some(name) = leading_ident(text) else {
        return;
    };
    if !out.contains(&name) {
        out.push(name);
    }
}

fn rank_at(
    symbol: &Symbol,
    from_file: &str,
    line: Option<u32>,
) -> (u8, u32, u8, u8, i32, usize, u32, String) {
    let local = line.is_some_and(|line| {
        symbol.kind == BINDING
            && symbol.path == from_file
            && symbol.start_line <= line
            && line <= symbol.end_line
    });
    let scope = if local {
        0
    } else if symbol.path == from_file {
        1
    } else {
        2
    };
    let tightness = if local {
        symbol.end_line.saturating_sub(symbol.start_line)
    } else {
        u32::MAX
    };
    // Without a use site, a function beats a same-named local.
    let binding_penalty = u8::from(line.is_none() && symbol.kind == BINDING);
    let (same, common, depth, start, path) = rank(symbol, from_file);
    (
        scope,
        tightness,
        binding_penalty,
        same,
        common,
        depth,
        start,
        path,
    )
}

fn rank(symbol: &Symbol, from_file: &str) -> (u8, i32, usize, u32, String) {
    let same = if symbol.path == from_file { 0 } else { 1 };
    let common = common_prefix(&symbol.path, from_file);
    let depth_gap = component_count(&symbol.path).abs_diff(component_count(from_file));
    (
        same,
        -(common as i32),
        depth_gap,
        symbol.start_line,
        symbol.path.clone(),
    )
}

fn common_prefix(left: &str, right: &str) -> usize {
    let left: Vec<&str> = left.split('/').filter(|part| !part.is_empty()).collect();
    let right: Vec<&str> = right.split('/').filter(|part| !part.is_empty()).collect();
    left.iter()
        .zip(right.iter())
        .take_while(|(a, b)| a == b)
        .count()
}

fn component_count(path: &str) -> usize {
    path.split('/').filter(|part| !part.is_empty()).count()
}

fn followed_by_call(bytes: &[u8], mut index: usize) -> bool {
    let mut spaces = 0;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() && spaces < 16 {
        index += 1;
        spaces += 1;
    }
    index < bytes.len() && bytes[index] == b'('
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn line_no(row: usize) -> u32 {
    u32::try_from(row).unwrap_or(u32::MAX).saturating_add(1)
}

fn rel_slash(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    if rel.as_os_str().is_empty() {
        return None;
    }
    Some(
        rel.components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::SystemTime;

    use super::MAX_FILE_BYTES;
    use super::index_repo;
    use super::mentions_call;

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir() -> TempDir {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("reviewable-sym-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    #[test]
    fn call_mentions_are_textual() {
        assert!(mentions_call("target();", "target"));
        assert!(mentions_call("foo.target();", "target"));
        assert!(mentions_call("target\n(\n", "target"));
        assert!(mentions_call("self.poll_highlight(ctx);", "poll_highlight"));
        assert!(mentions_call("Type::show_diff(ui);", "show_diff"));
        assert!(mentions_call("foo.show_diff(ui);", "show_diff"));
        assert!(!mentions_call("target_name();", "target"));
        assert!(!mentions_call("my_target();", "target"));
        assert!(!mentions_call("Target();", "target"));
        assert!(!mentions_call("let target = 1;", "target"));
        assert!(!mentions_call(
            "self.poll_highlight_wait = None;",
            "poll_highlight"
        ));
    }

    #[test]
    fn edge_sites_are_calls_in_source_order_not_the_definition() {
        let temp = temp_dir();
        fs::write(
            temp.0.join("ui.rs"),
            "\
fn caller() {
    self.show_cursor(1);
    Type::show_cursor(2);
}
fn show_cursor() {}
",
        )
        .unwrap();
        let index = index_repo(&temp.0);
        let caller = index
            .symbols
            .iter()
            .find(|symbol| symbol.name == "caller")
            .unwrap();
        let definition = index
            .symbols
            .iter()
            .find(|symbol| symbol.name == "show_cursor")
            .unwrap();
        let from = format!("{}:{}:caller", caller.path, caller.start_line);
        let to = format!("{}:{}:show_cursor", definition.path, definition.start_line);
        let sites = super::sites_for_edge(&index, &from, &to);
        assert_eq!(
            sites
                .iter()
                .map(|site| site.text.as_str())
                .collect::<Vec<_>>(),
            vec!["self.show_cursor(", "Type::show_cursor("]
        );
        assert!(sites.iter().all(|site| site.line != definition.start_line));
        assert!(sites.iter().all(|site| site.path == caller.path));
    }

    #[test]
    fn method_and_qualified_calls_are_callers() {
        let temp = temp_dir();
        fs::write(
            temp.0.join("ui.rs"),
            "\
fn logic() {
    self.poll_highlight(ctx);
}
fn poll_highlight() {}
fn typed() {
    Type::show_diff(ui);
}
fn field() {
    foo.show_diff(ui);
}
fn show_diff() {}
fn lonely() {}
",
        )
        .unwrap();
        let index = index_repo(&temp.0);
        let path = index.textual_call_path("poll_highlight");
        assert!(path.chains.iter().any(|chain| {
            chain.first().is_some_and(|site| site.name == "logic")
                && chain
                    .last()
                    .is_some_and(|site| site.name == "poll_highlight")
        }));
        let show = index.textual_call_path("show_diff");
        assert!(show.chains.iter().any(|chain| {
            chain.iter().any(|site| site.name == "typed")
                && chain.last().is_some_and(|site| site.name == "show_diff")
        }));
        assert!(
            show.chains
                .iter()
                .any(|chain| chain.iter().any(|site| site.name == "field"))
        );
        assert!(index.textual_call_path("lonely").chains.is_empty());
    }

    #[test]
    fn local_let_is_not_a_toolbar_target_and_beats_a_far_function() {
        let temp = temp_dir();
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::write(temp.0.join("src/far.rs"), "fn message() {}\n").unwrap();
        fs::write(
            temp.0.join("src/near.rs"),
            "\
fn demo(name: &str) {
    let message = 1;
    for item in [1, 2] {
        let _ = message;
        let _ = item;
        let _ = name;
    }
    let _ = greet();
}
fn greet() {}
const FLAG: i32 = 1;
",
        )
        .unwrap();
        fs::write(
            temp.0.join("app.py"),
            "\
def greet(name):
    value = name
    return value
",
        )
        .unwrap();
        fs::write(
            temp.0.join("web.js"),
            "\
function greet(name) {
  const value = name;
  return value;
}
const FLAG = 1;
",
        )
        .unwrap();
        fs::write(
            temp.0.join("web.ts"),
            "\
function greet(name: string): number {
  const value = 1;
  return value;
}
",
        )
        .unwrap();
        let index = index_repo(&temp.0);
        assert!(!index.toolbar_target("message", "src/near.rs", Some(4)));
        assert!(index.toolbar_target("greet", "src/near.rs", Some(8)));
        assert!(index.toolbar_target("FLAG", "src/near.rs", Some(11)));
        let resolved = index.resolve_at("message", "src/near.rs", Some(4)).unwrap();
        assert_eq!(resolved.best.kind, "binding");
        assert_eq!(resolved.best.path, "src/near.rs");
        assert!(
            resolved
                .alternatives
                .iter()
                .any(|symbol| symbol.kind == "function" && symbol.path == "src/far.rs")
        );
        assert_eq!(
            index
                .resolve_at("name", "src/near.rs", Some(6))
                .unwrap()
                .best
                .kind,
            "binding"
        );
        assert_eq!(
            index
                .resolve_at("item", "src/near.rs", Some(5))
                .unwrap()
                .best
                .kind,
            "binding"
        );
        let item = index.resolve_at("item", "src/near.rs", Some(5)).unwrap();
        assert_eq!(item.best.start_line, 3);
        assert!(item.best.end_line < 8);
        assert_eq!(
            index
                .resolve_at("item", "src/near.rs", Some(8))
                .unwrap()
                .best
                .path,
            "src/near.rs"
        );
        assert_eq!(
            index
                .resolve_at("value", "app.py", Some(3))
                .unwrap()
                .best
                .kind,
            "binding"
        );
        assert_eq!(
            index
                .resolve_at("name", "app.py", Some(3))
                .unwrap()
                .best
                .kind,
            "binding"
        );
        assert!(index.toolbar_target("greet", "web.js", Some(2)));
        assert!(!index.toolbar_target("value", "web.js", Some(3)));
        assert!(index.toolbar_target("FLAG", "web.js", Some(5)));
        assert_eq!(
            index
                .resolve_at("name", "web.ts", Some(3))
                .unwrap()
                .best
                .kind,
            "binding"
        );
        assert!(!index.toolbar_target("value", "web.ts", Some(3)));
    }

    #[test]
    fn indexes_rust_python_and_typescript_and_builds_a_call_path() {
        let temp = temp_dir();
        fs::write(
            temp.0.join("lib.rs"),
            "\
struct Greeter;
impl Greeter {
    fn hello(&self) {}
}
fn mid() { caller(); }
fn caller() { target(); }
fn target() {}
",
        )
        .unwrap();
        fs::write(temp.0.join("app.py"), "def greet(name):\n    return name\n").unwrap();
        fs::write(
            temp.0.join("web.ts"),
            "interface Item { id: number }\nfunction load(item: Item) { return item; }\nconst arrow = () => 1;\n",
        )
        .unwrap();
        let index = index_repo(&temp.0);
        let greeter = index.resolve("Greeter", "lib.rs").unwrap();
        assert_eq!(greeter.best.kind, "struct");
        let hello = index.resolve("hello", "lib.rs").unwrap();
        assert_eq!(hello.best.kind, "function");
        assert_eq!(hello.best.enclosing.as_deref(), Some("Greeter"));
        assert!(hello.best.signature.contains("fn hello"));
        assert!(index.resolve("greet", "app.py").is_some());
        assert_eq!(
            index.resolve("Item", "web.ts").unwrap().best.kind,
            "interface"
        );
        assert_eq!(
            index.resolve("load", "web.ts").unwrap().best.kind,
            "function"
        );
        assert_eq!(
            index.resolve("arrow", "web.ts").unwrap().best.kind,
            "function"
        );

        let path = index.textual_call_path("target");
        assert!(path.chains.iter().any(|chain| {
            chain
                .iter()
                .map(|site| site.name.as_str())
                .collect::<Vec<_>>()
                == ["mid", "caller", "target"]
        }));
        let enclosing = index
            .enclosing_function("lib.rs", hello.best.start_line)
            .unwrap();
        assert_eq!(enclosing.name, "hello");
    }

    #[test]
    fn nearest_definition_prefers_the_closer_file_and_skips_build_dirs() {
        let temp = temp_dir();
        fs::create_dir_all(temp.0.join("src/near")).unwrap();
        fs::create_dir_all(temp.0.join("src/far")).unwrap();
        fs::create_dir_all(temp.0.join("target")).unwrap();
        fs::write(temp.0.join("src/near/a.rs"), "fn foo() {}\n").unwrap();
        fs::write(temp.0.join("src/far/b.rs"), "fn foo() {}\n").unwrap();
        fs::write(temp.0.join("target/skip.rs"), "fn hidden_build_fn() {}\n").unwrap();
        let big = temp.0.join("src/big.rs");
        fs::write(
            &big,
            vec![b'a'; usize::try_from(MAX_FILE_BYTES).unwrap() + 8],
        )
        .unwrap();
        let index = index_repo(&temp.0);
        let resolved = index.resolve("foo", "src/near/c.rs").unwrap();
        assert_eq!(resolved.best.path, "src/near/a.rs");
        assert!(
            resolved
                .alternatives
                .iter()
                .any(|symbol| symbol.path == "src/far/b.rs")
        );
        assert!(index.resolve("hidden_build_fn", "").is_none());
        assert!(
            !index
                .symbols
                .iter()
                .any(|symbol| symbol.path == "src/big.rs")
        );
        assert!(index.files_skipped >= 1);
    }

    #[test]
    fn pub_super_fn_is_callable_after_an_earlier_file_fills_the_cap() {
        let temp = temp_dir();
        let mut filler = String::from("fn filler() {\n");
        for index in 0..2_100 {
            filler.push_str(&format!("    let v{index} = {index};\n"));
        }
        filler.push_str("}\n");
        fs::write(temp.0.join("a_fill.rs"), filler).unwrap();
        fs::write(temp.0.join("m_other.rs"), "fn ease_to_line() {}\n").unwrap();
        fs::write(
            temp.0.join("z_call.rs"),
            "\
pub(super) fn scroll_code() {
    ease_to_line(ui, line, range.start, rows);
}
pub(super) fn ease_to_line(ui: u32, line: u32, first_row: usize, rows: usize) {}
pub(crate) fn crate_fn() {}
pub(in crate::ui) fn in_path() {}
fn private_fn() {}
fn outer() {
    fn nested() {
        ease_to_line(ui, line, range.start, rows);
    }
    let message = 1;
    let _ = message;
}
struct Unit;
impl Unit {
    pub(super) fn method(&self) {}
}
trait Task {
    fn work(&self);
}
",
        )
        .unwrap();
        let index = index_repo(&temp.0);
        let find = |name: &str, path: &str| {
            index
                .symbols
                .iter()
                .find(|symbol| symbol.name == name && symbol.path == path)
                .unwrap_or_else(|| panic!("missing {name} in {path}"))
        };
        let ease = find("ease_to_line", "z_call.rs");
        let scroll = find("scroll_code", "z_call.rs");
        let call_line = scroll.start_line + 1;
        assert_eq!(ease.kind, "function");
        assert!(index.toolbar_target("ease_to_line", "z_call.rs", Some(ease.start_line)));
        assert!(index.toolbar_target("ease_to_line", "z_call.rs", Some(call_line)));
        let resolved = index
            .resolve_at("ease_to_line", "z_call.rs", Some(call_line))
            .unwrap();
        assert_eq!(resolved.best.path, "z_call.rs");
        assert_eq!(resolved.best.start_line, ease.start_line);
        assert_eq!(resolved.best.kind, "function");
        assert!(
            resolved
                .alternatives
                .iter()
                .any(|symbol| symbol.path == "m_other.rs" && symbol.name == "ease_to_line")
        );
        for name in [
            "crate_fn",
            "in_path",
            "private_fn",
            "nested",
            "method",
            "work",
        ] {
            let symbol = find(name, "z_call.rs");
            assert_eq!(symbol.kind, "function", "{name}");
            assert!(
                index.toolbar_target(name, "z_call.rs", Some(symbol.start_line)),
                "{name}"
            );
        }
        let message = find("message", "z_call.rs");
        assert_eq!(message.kind, "binding");
        assert!(!index.toolbar_target("message", "z_call.rs", Some(message.start_line)));
        let path = index.textual_call_path("ease_to_line");
        assert!(path.definitions >= 2);
        assert!(path.chains.iter().any(|chain| {
            chain.iter().any(|site| {
                site.name == "scroll_code"
                    && site.path == "z_call.rs"
                    && site.line == scroll.start_line
            })
        }));
        let from = format!("{}:{}:scroll_code", scroll.path, scroll.start_line);
        let to = format!("{}:{}:ease_to_line", ease.path, ease.start_line);
        let sites = super::sites_for_edge(&index, &from, &to);
        assert!(
            sites.iter().any(|site| {
                site.line == call_line && site.path == "z_call.rs" && site.text == "ease_to_line("
            }),
            "{sites:?}"
        );
        let nested = find("nested", "z_call.rs");
        let nested_sites = super::call_sites_in(nested, "ease_to_line");
        assert!(
            nested_sites
                .iter()
                .any(|site| site.text == "ease_to_line(" && site.path == "z_call.rs")
        );
        assert!(index.truncated);
        assert!(
            index
                .symbols
                .iter()
                .any(|symbol| symbol.path == "z_call.rs")
        );
    }
}
