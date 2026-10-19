//! Packed file model and the queries the review UI needs.
//!
//! Line and column are not stored on each row. A newline table recovers them
//! from a byte offset. Read and write references are optional: a click can
//! resolve a name through the symbol table.

use std::collections::HashMap;

pub const NONE: u32 = u32::MAX;

pub const KIND_FN: u8 = 1;
pub const KIND_CLASS: u8 = 2;
pub const KIND_STRUCT: u8 = 3;
pub const KIND_ENUM: u8 = 4;
pub const KIND_UNION: u8 = 5;
pub const KIND_TRAIT: u8 = 6;
pub const KIND_IMPL: u8 = 7;
pub const KIND_TYPE: u8 = 8;
pub const KIND_IFACE: u8 = 9;
pub const KIND_MOD: u8 = 10;
pub const KIND_CONST: u8 = 11;
pub const KIND_FIELD: u8 = 12;
pub const KIND_VAR: u8 = 13;
pub const KIND_MACRO: u8 = 14;

pub const ROLE_ITEM: u8 = 0;
pub const ROLE_METHOD: u8 = 1;
pub const ROLE_NESTED: u8 = 2;
pub const ROLE_CLOSURE: u8 = 3;
pub const ROLE_PARAM: u8 = 4;
pub const ROLE_LOCAL: u8 = 5;
pub const ROLE_VARIANT: u8 = 6;
pub const ROLE_STATIC: u8 = 7;
pub const ROLE_CONSTRUCTOR: u8 = 8;
pub const ROLE_RECEIVER: u8 = 9;

pub const REF_CALL: u8 = 1;
pub const REF_TYPE: u8 = 2;
pub const REF_WRITE: u8 = 3;
pub const REF_READ: u8 = 4;
pub const REF_IMPORT: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
    Go,
    Java,
    C,
}

impl Lang {
    pub fn name(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Python => "python",
            Self::JavaScript => "javascript",
            Self::TypeScript => "typescript",
            Self::Tsx => "tsx",
            Self::Go => "go",
            Self::Java => "java",
            Self::C => "c",
        }
    }

    pub fn grammar(self) -> tree_sitter::Language {
        match self {
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::Go => tree_sitter_go::LANGUAGE.into(),
            Self::Java => tree_sitter_java::LANGUAGE.into(),
            Self::C => tree_sitter_c::LANGUAGE.into(),
        }
    }
}

pub fn kind_name(kind: u8) -> &'static str {
    match kind {
        KIND_FN => "fn",
        KIND_CLASS => "class",
        KIND_STRUCT => "struct",
        KIND_ENUM => "enum",
        KIND_UNION => "union",
        KIND_TRAIT => "trait",
        KIND_IMPL => "impl",
        KIND_TYPE => "type",
        KIND_IFACE => "iface",
        KIND_MOD => "mod",
        KIND_CONST => "const",
        KIND_FIELD => "field",
        KIND_VAR => "var",
        KIND_MACRO => "macro",
        _ => "?",
    }
}

pub fn role_name(role: u8) -> &'static str {
    match role {
        ROLE_ITEM => "item",
        ROLE_METHOD => "method",
        ROLE_NESTED => "nested",
        ROLE_CLOSURE => "closure",
        ROLE_PARAM => "param",
        ROLE_LOCAL => "local",
        ROLE_VARIANT => "variant",
        ROLE_STATIC => "static",
        ROLE_CONSTRUCTOR => "constructor",
        ROLE_RECEIVER => "receiver",
        _ => "?",
    }
}

pub fn ref_name(kind: u8) -> &'static str {
    match kind {
        REF_CALL => "call",
        REF_TYPE => "type",
        REF_WRITE => "write",
        REF_READ => "read",
        REF_IMPORT => "import",
        _ => "?",
    }
}

#[derive(Clone, Debug, rkyv::Archive, rkyv::Serialize, serde::Serialize)]
pub struct PackedSym {
    pub kind: u8,
    pub role: u8,
    pub name: u32,
    pub parent: u32,
    pub name_byte: u32,
    pub span_start: u32,
    pub span_end: u32,
    /// Exclusive byte where the name stops being visible.
    ///
    /// Equal to `span_end` for a function, type, or other nested syntax node.
    /// A binding keeps a short syntax span and a scope that runs to the end of
    /// its block, so later bindings overlap it.
    pub scope_end: u32,
    pub sig_end: u32,
}

#[derive(Clone, Debug, rkyv::Archive, rkyv::Serialize, serde::Serialize)]
pub struct PackedSite {
    pub origin: u32,
    pub name: u32,
    pub ref_kind: u8,
    pub start: u32,
    pub end: u32,
    pub target: u32,
}

#[derive(Clone, Debug, rkyv::Archive, rkyv::Serialize, serde::Serialize)]
pub struct PackedFile {
    pub strings: Vec<String>,
    pub symbols: Vec<PackedSym>,
    pub sites: Vec<PackedSite>,
    pub by_name: Vec<(u32, u32)>,
    pub span_order: Vec<u32>,
    pub newlines: Vec<u32>,
}

pub fn is_container(kind: u8) -> bool {
    matches!(
        kind,
        KIND_FN
            | KIND_CLASS
            | KIND_STRUCT
            | KIND_ENUM
            | KIND_UNION
            | KIND_TRAIT
            | KIND_IMPL
            | KIND_TYPE
            | KIND_IFACE
            | KIND_MOD
            | KIND_CONST
            | KIND_MACRO
    )
}

pub fn newlines(src: &str) -> Vec<u32> {
    let mut out = Vec::with_capacity(src.bytes().filter(|byte| *byte == b'\n').count() + 1);
    out.push(0);
    for (index, byte) in src.bytes().enumerate() {
        if byte == b'\n' {
            out.push(u32::try_from(index + 1).unwrap_or(u32::MAX));
        }
    }
    out
}

/// 1-based line and column. Column counts Unicode scalars on that line.
#[cfg_attr(not(test), allow(dead_code))]
pub fn line_col(src: &str, table: &[u32], byte: u32) -> (u32, u32) {
    let byte_usize = usize::try_from(byte).unwrap_or(src.len()).min(src.len());
    let index = table
        .partition_point(|start| *start <= byte)
        .saturating_sub(1);
    let start = usize::try_from(table.get(index).copied().unwrap_or(0)).unwrap_or(0);
    let start = start.min(byte_usize);
    let col = src
        .get(start..byte_usize)
        .map(|text| text.chars().count())
        .unwrap_or(0);
    (
        u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1),
        u32::try_from(col).unwrap_or(u32::MAX).saturating_add(1),
    )
}

pub fn finish(
    strings: Vec<String>,
    symbols: Vec<PackedSym>,
    sites: Vec<PackedSite>,
    src: &str,
) -> PackedFile {
    let mut by_name: Vec<(u32, u32)> = symbols
        .iter()
        .enumerate()
        .map(|(index, symbol)| (symbol.name, u32::try_from(index).unwrap_or(NONE)))
        .collect();
    by_name.sort_by_key(|pair| (pair.0, pair.1));
    let mut span_order: Vec<u32> = (0..symbols.len())
        .map(|index| u32::try_from(index).unwrap_or(NONE))
        .collect();
    span_order.sort_by(|&left, &right| {
        let a = &symbols[left as usize];
        let b = &symbols[right as usize];
        a.span_start
            .cmp(&b.span_start)
            .then(b.span_end.cmp(&a.span_end))
            .then(left.cmp(&right))
    });
    PackedFile {
        strings,
        symbols,
        sites,
        by_name,
        span_order,
        newlines: newlines(src),
    }
}

pub fn innermost(file: &PackedFile, byte: u32) -> Option<u32> {
    let index = file
        .span_order
        .partition_point(|&id| file.symbols[id as usize].span_start <= byte);
    if index == 0 {
        return None;
    }
    let mut id = file.span_order[index - 1];
    for _ in 0..64 {
        let symbol = &file.symbols[id as usize];
        if symbol.span_start <= byte && byte < symbol.span_end {
            return Some(id);
        }
        if symbol.parent == NONE {
            return None;
        }
        id = symbol.parent;
    }
    None
}

pub fn innermost_linear(symbols: &[PackedSym], byte: u32) -> Option<u32> {
    innermost_linear_where(symbols, byte, |_| true)
}

pub fn innermost_linear_where(
    symbols: &[PackedSym],
    byte: u32,
    keep: impl Fn(&PackedSym) -> bool,
) -> Option<u32> {
    let mut best: Option<(u32, u32)> = None;
    for (index, symbol) in symbols.iter().enumerate() {
        if !keep(symbol) {
            continue;
        }
        if symbol.span_start <= byte && byte < symbol.span_end {
            let len = symbol.span_end - symbol.span_start;
            let id = u32::try_from(index).unwrap_or(NONE);
            if best.map(|(prev, _)| len < prev).unwrap_or(true) {
                best = Some((len, id));
            }
        }
    }
    best.map(|(_, id)| id)
}

pub fn scope_span_order(file: &PackedFile) -> Vec<u32> {
    let mut ids: Vec<u32> = (0..file.symbols.len())
        .map(|index| u32::try_from(index).unwrap_or(NONE))
        .collect();
    ids.sort_by(|&left, &right| {
        let a = &file.symbols[left as usize];
        let b = &file.symbols[right as usize];
        a.span_start
            .cmp(&b.span_start)
            .then(b.scope_end.cmp(&a.scope_end))
            .then(left.cmp(&right))
    });
    ids
}

/// Parent walk that treats `scope_end` as the span end.
///
/// Sibling bindings overlap, so this misses a binding that still covers the byte.
pub fn innermost_scope(file: &PackedFile, order: &[u32], byte: u32) -> Option<u32> {
    let index = order.partition_point(|&id| file.symbols[id as usize].span_start <= byte);
    if index == 0 {
        return None;
    }
    let mut id = order[index - 1];
    for _ in 0..64 {
        if id == NONE || id as usize >= file.symbols.len() {
            return None;
        }
        let symbol = &file.symbols[id as usize];
        if symbol.span_start <= byte && byte < symbol.scope_end {
            return Some(id);
        }
        id = symbol.parent;
    }
    None
}

pub fn tightest_scope(file: &PackedFile, byte: u32) -> Option<u32> {
    let mut best: Option<(u32, u32)> = None;
    for (index, symbol) in file.symbols.iter().enumerate() {
        if symbol.span_start <= byte && byte < symbol.scope_end {
            let len = symbol.scope_end - symbol.span_start;
            let id = u32::try_from(index).unwrap_or(NONE);
            if best.map(|(prev, _)| len < prev).unwrap_or(true) {
                best = Some((len, id));
            }
        }
    }
    best.map(|(_, id)| id)
}

pub fn name_hits(file: &PackedFile, name: u32) -> &[(u32, u32)] {
    let start = file.by_name.partition_point(|pair| pair.0 < name);
    let end = start + file.by_name[start..].partition_point(|pair| pair.0 == name);
    &file.by_name[start..end]
}

/// Same-file target for a use at `byte` of string `name`.
///
/// The tightest symbol with that name whose scope covers the byte wins. That is
/// a local, a parameter, or the enclosing function on a recursive call. When
/// nothing covers the byte, a single other definition in the file is the
/// target. Several definitions stay unresolved.
pub fn resolve_name(file: &PackedFile, name: u32, byte: u32) -> Option<u32> {
    let hits = name_hits(file, name);
    let mut best: Option<(u32, u32)> = None;
    let mut outside: Vec<u32> = Vec::new();
    for &(_, id) in hits {
        let symbol = &file.symbols[id as usize];
        if symbol.span_start <= byte && byte < symbol.scope_end {
            let len = symbol.scope_end - symbol.span_start;
            if best.map(|(prev, _)| len < prev).unwrap_or(true) {
                best = Some((len, id));
            }
        } else if symbol.kind != KIND_VAR {
            outside.push(id);
        }
    }
    if let Some((_, id)) = best {
        return Some(id);
    }
    if outside.len() == 1 {
        return Some(outside[0]);
    }
    None
}

pub fn address(file: &PackedFile, id: u32) -> String {
    let mut parts = Vec::new();
    let mut cur = id;
    for _ in 0..64 {
        if cur == NONE || cur as usize >= file.symbols.len() {
            break;
        }
        let symbol = &file.symbols[cur as usize];
        let name = file
            .strings
            .get(symbol.name as usize)
            .map(String::as_str)
            .unwrap_or("_");
        parts.push(format!(
            "{}:{}@b{}",
            kind_name(symbol.kind),
            encode_name(name),
            symbol.name_byte
        ));
        cur = symbol.parent;
    }
    parts.reverse();
    format!("#sym/{}", parts.join("/"))
}

fn encode_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for byte in name.bytes() {
        let plain = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if plain {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}

pub fn name_map(file: &PackedFile) -> HashMap<u32, Vec<u32>> {
    let mut map: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(name, id) in &file.by_name {
        map.entry(name).or_default().push(id);
    }
    map
}

pub fn filtered_archive_len(
    file: &PackedFile,
    keep_site: impl Fn(&PackedSite) -> bool,
    keep_sym: impl Fn(&PackedSym) -> bool,
) -> usize {
    let symbols: Vec<PackedSym> = file
        .symbols
        .iter()
        .filter(|symbol| keep_sym(symbol))
        .cloned()
        .collect();
    let sites: Vec<PackedSite> = file
        .sites
        .iter()
        .filter(|site| keep_site(site))
        .cloned()
        .collect();
    // Rebuild the small indexes so the archive matches what we would store.
    let packed = finish(file.strings.clone(), symbols, sites, "");
    // `finish` recomputes newlines from empty src. Restore the real table.
    let packed = PackedFile {
        newlines: file.newlines.clone(),
        ..packed
    };
    match rkyv::to_bytes::<rkyv::rancor::Error>(&packed) {
        Ok(bytes) => bytes.len(),
        Err(_) => 0,
    }
}

pub fn archive_len(file: &PackedFile) -> usize {
    match rkyv::to_bytes::<rkyv::rancor::Error>(file) {
        Ok(bytes) => bytes.len(),
        Err(_) => 0,
    }
}

pub fn json_len(file: &PackedFile) -> usize {
    serde_json::to_vec(file)
        .map(|bytes| bytes.len())
        .unwrap_or(0)
}

/// Bytes if every function kept its own signature and body strings, the way
/// the prototype does, capped the same way (160 and 8 KiB).
pub fn prototype_text_bytes(file: &PackedFile) -> u64 {
    let mut total = 0u64;
    for symbol in &file.symbols {
        if symbol.kind != KIND_FN {
            continue;
        }
        let sig = u64::from(symbol.sig_end.saturating_sub(symbol.span_start).min(160));
        let body = u64::from(symbol.span_end.saturating_sub(symbol.sig_end).min(8 * 1024));
        total += sig + body;
    }
    total
}

pub fn kept_call_like(site: &PackedSite) -> bool {
    matches!(site.ref_kind, REF_CALL | REF_TYPE | REF_IMPORT)
}
