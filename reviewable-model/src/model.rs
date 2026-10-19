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

/// One symbol row. The layout is 32 bytes: two kind bytes, padding, then
/// seven `u32`s. Line and column stay on the newline table.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct PackedSym {
    pub kind: u8,
    pub role: u8,
    pub pad: u16,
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

/// One reference row. The layout is 24 bytes. `target` is [`NONE`] until
/// same-file resolution fills it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct PackedSite {
    pub origin: u32,
    pub name: u32,
    pub ref_kind: u8,
    pub pad: [u8; 3],
    pub start: u32,
    pub end: u32,
    pub target: u32,
}

#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct PackedFile {
    pub strings: Vec<String>,
    pub symbols: Vec<PackedSym>,
    pub sites: Vec<PackedSite>,
    /// `(name id, symbol id)` sorted by name id, then symbol id.
    pub by_name: Vec<(u32, u32)>,
    /// Symbol ids ordered by name byte, then id. A byte can hit a short list.
    pub by_name_byte: Vec<u32>,
    /// Symbol ids ordered by syntax span start. When two spans start together,
    /// the inner span (the one that ends sooner) is later.
    pub span_order: Vec<u32>,
    pub newlines: Vec<u32>,
    pub src_len: u32,
    /// Tightest syntax span covering each line, or [`NONE`].
    pub line_index: Vec<u32>,
    pub caller_ids: Vec<u32>,
    /// Two `u32`s per symbol: start and end into [`Self::caller_ids`].
    pub caller_range: Vec<u32>,
    pub callee_ids: Vec<u32>,
    pub callee_range: Vec<u32>,
    /// Inclusive-exclusive byte spans of field and attribute names.
    pub field_spans: Vec<(u32, u32)>,
    /// Inclusive-exclusive byte spans of `obj.name(` callees.
    pub method_spans: Vec<(u32, u32)>,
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
    field_spans: Vec<(u32, u32)>,
    method_spans: Vec<(u32, u32)>,
) -> PackedFile {
    let src_len = u32::try_from(src.len()).unwrap_or(u32::MAX);
    let newlines = newlines(src);
    index_file(
        strings,
        symbols,
        sites,
        newlines,
        src_len,
        field_spans,
        method_spans,
    )
}

pub fn index_file(
    strings: Vec<String>,
    symbols: Vec<PackedSym>,
    sites: Vec<PackedSite>,
    newlines: Vec<u32>,
    src_len: u32,
    field_spans: Vec<(u32, u32)>,
    method_spans: Vec<(u32, u32)>,
) -> PackedFile {
    let by_name = by_name_index(&symbols);
    let by_name_byte = name_byte_order(&symbols);
    let span_order = span_order_of(&symbols);
    let line_index = line_index(&symbols, &newlines, src_len);
    let empty_ranges = vec![0; symbols.len().saturating_mul(2)];
    PackedFile {
        strings,
        symbols,
        sites,
        by_name,
        by_name_byte,
        span_order,
        newlines,
        src_len,
        line_index,
        caller_ids: Vec::new(),
        caller_range: empty_ranges.clone(),
        callee_ids: Vec::new(),
        callee_range: empty_ranges,
        field_spans,
        method_spans,
    }
}

fn by_name_index(symbols: &[PackedSym]) -> Vec<(u32, u32)> {
    let mut by_name: Vec<(u32, u32)> = symbols
        .iter()
        .enumerate()
        .map(|(index, symbol)| (symbol.name, u32::try_from(index).unwrap_or(NONE)))
        .collect();
    by_name.sort_by_key(|pair| (pair.0, pair.1));
    by_name
}

fn name_byte_order(symbols: &[PackedSym]) -> Vec<u32> {
    let mut ids: Vec<u32> = (0..symbols.len())
        .map(|index| u32::try_from(index).unwrap_or(NONE))
        .collect();
    ids.sort_by(|&left, &right| {
        let a = &symbols[left as usize];
        let b = &symbols[right as usize];
        a.name_byte.cmp(&b.name_byte).then(left.cmp(&right))
    });
    ids
}

fn span_order_of(symbols: &[PackedSym]) -> Vec<u32> {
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
    span_order
}

/// Tightest syntax span that covers the whole line. A binding's span is its
/// name, so a later line in the block lands on the enclosing function or type.
pub fn line_index(symbols: &[PackedSym], newlines: &[u32], src_len: u32) -> Vec<u32> {
    let mut index = vec![NONE; newlines.len()];
    for (line, &start) in newlines.iter().enumerate() {
        let end = newlines.get(line + 1).copied().unwrap_or(src_len);
        if end <= start {
            continue;
        }
        let mut best: Option<(u32, u32)> = None;
        for (id, symbol) in symbols.iter().enumerate() {
            if symbol.span_start <= start && end <= symbol.span_end {
                let len = symbol.span_end - symbol.span_start;
                let id = u32::try_from(id).unwrap_or(NONE);
                if best.map(|(prev, _)| len < prev).unwrap_or(true) {
                    best = Some((len, id));
                }
            }
        }
        if let Some((_, id)) = best {
            index[line] = id;
        }
    }
    index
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
/// See [`resolve_kept`]. Several definitions stay unresolved (`None`).
pub fn resolve_name(file: &PackedFile, name: u32, byte: u32) -> Option<u32> {
    resolve_kept(file, name, byte, |_| true).unique()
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

pub(crate) fn encode_name(name: &str) -> String {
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

/// Check the archive with `access`, then copy the stored tables.
///
/// The copy does not walk the syntax tree again and does not rebuild the
/// indexes. Queries use those stored tables.
pub fn from_archived_bytes(bytes: &[u8]) -> Option<PackedFile> {
    let archived = rkyv::access::<ArchivedPackedFile, rkyv::rancor::Error>(bytes).ok()?;
    rkyv::deserialize::<PackedFile, rkyv::rancor::Error>(archived).ok()
}

pub fn kept_call_like(site: &PackedSite) -> bool {
    matches!(site.ref_kind, REF_CALL | REF_TYPE | REF_IMPORT)
}

/// Drop bare closures and read/write references, resolve same-file targets,
/// and fill caller and callee slices. This is the archived file model.
pub fn publish(file: PackedFile) -> PackedFile {
    let drop_closure = |symbol: &PackedSym| {
        symbol.kind == KIND_FN
            && symbol.role == ROLE_CLOSURE
            && file
                .strings
                .get(symbol.name as usize)
                .is_some_and(|name| name == "_")
    };
    let mut dropped = vec![false; file.symbols.len()];
    for (index, symbol) in file.symbols.iter().enumerate() {
        if drop_closure(symbol) {
            dropped[index] = true;
        }
    }
    let mut new_id = vec![NONE; file.symbols.len()];
    let mut symbols = Vec::new();
    for (index, symbol) in file.symbols.iter().enumerate() {
        if dropped[index] {
            continue;
        }
        new_id[index] = u32::try_from(symbols.len()).unwrap_or(NONE);
        symbols.push(*symbol);
    }
    for symbol in &mut symbols {
        symbol.parent = remap_parent(symbol.parent, &file.symbols, &dropped, &new_id);
    }
    let mut sites = Vec::new();
    for site in &file.sites {
        if !kept_call_like(site) {
            continue;
        }
        let mut site = *site;
        site.origin = remap_parent(site.origin, &file.symbols, &dropped, &new_id);
        site.target = NONE;
        sites.push(site);
    }
    let strings = file.strings;
    let newlines = file.newlines;
    let src_len = file.src_len;
    let field_spans = file.field_spans;
    let method_spans = file.method_spans;
    let mut packed = index_file(
        strings,
        symbols,
        sites,
        newlines,
        src_len,
        field_spans,
        method_spans,
    );
    link_targets(&mut packed);
    fill_calls(&mut packed);
    packed
}

fn remap_parent(mut id: u32, symbols: &[PackedSym], dropped: &[bool], new_id: &[u32]) -> u32 {
    for _ in 0..64 {
        if id == NONE {
            return NONE;
        }
        let Ok(index) = usize::try_from(id) else {
            return NONE;
        };
        if index >= symbols.len() {
            return NONE;
        }
        if !dropped[index] {
            return new_id[index];
        }
        id = symbols[index].parent;
    }
    NONE
}

fn link_targets(file: &mut PackedFile) {
    let count = file.sites.len();
    for index in 0..count {
        let name = file.sites[index].name;
        let byte = file.sites[index].start;
        let kind = file.sites[index].ref_kind;
        let target = if kind == REF_CALL {
            resolve_kept(file, name, byte, |sym| sym.kind == KIND_FN).unique()
        } else {
            resolve_kept(file, name, byte, |sym| {
                sym.kind != KIND_VAR && sym.kind != KIND_FIELD
            })
            .unique()
        };
        file.sites[index].target = target.unwrap_or(NONE);
    }
}

fn fill_calls(file: &mut PackedFile) {
    let mut callers: Vec<Vec<u32>> = vec![Vec::new(); file.symbols.len()];
    let mut callees: Vec<Vec<u32>> = vec![Vec::new(); file.symbols.len()];
    for site in &file.sites {
        if site.ref_kind != REF_CALL || site.target == NONE || site.origin == NONE {
            continue;
        }
        let Some(origin) = file.symbols.get(site.origin as usize) else {
            continue;
        };
        let Some(target) = file.symbols.get(site.target as usize) else {
            continue;
        };
        if origin.kind != KIND_FN || target.kind != KIND_FN {
            continue;
        }
        let list = &mut callers[site.target as usize];
        if !list.contains(&site.origin) {
            list.push(site.origin);
        }
        let list = &mut callees[site.origin as usize];
        if !list.contains(&site.target) {
            list.push(site.target);
        }
    }
    pack_ranges(&mut file.caller_ids, &mut file.caller_range, &callers);
    pack_ranges(&mut file.callee_ids, &mut file.callee_range, &callees);
}

fn pack_ranges(ids: &mut Vec<u32>, ranges: &mut Vec<u32>, lists: &[Vec<u32>]) {
    ids.clear();
    ranges.clear();
    for list in lists {
        let start = u32::try_from(ids.len()).unwrap_or(u32::MAX);
        ids.extend(list.iter().copied());
        let end = u32::try_from(ids.len()).unwrap_or(u32::MAX);
        ranges.push(start);
        ranges.push(end);
    }
}

/// Same-file resolution for one name at one byte.
///
/// The tightest symbol whose scope covers the byte wins. That is a local, a
/// parameter, or the enclosing function. Otherwise the unique definition under
/// the tightest container that covers the byte wins, which separates two
/// modules that reuse a name. Several definitions under that container stay
/// unresolved. A single other definition in the file is the target when no
/// container covers the use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolvedId {
    Unique(u32),
    Candidates(Vec<u32>),
}

impl ResolvedId {
    pub fn unique(self) -> Option<u32> {
        match self {
            Self::Unique(id) => Some(id),
            Self::Candidates(ids) if ids.len() == 1 => ids.into_iter().next(),
            Self::Candidates(_) => None,
        }
    }

    pub fn is_unique(&self) -> bool {
        matches!(self, Self::Unique(_))
    }
}

pub fn resolve_kept(
    file: &PackedFile,
    name: u32,
    byte: u32,
    keep: impl Fn(&PackedSym) -> bool,
) -> ResolvedId {
    let hits = name_hits(file, name);
    let mut best: Option<(u32, u32)> = None;
    let mut outside = Vec::new();
    let mut idle_vars = Vec::new();
    for &(_, id) in hits {
        let Some(symbol) = file.symbols.get(id as usize) else {
            continue;
        };
        if !keep(symbol) {
            continue;
        }
        if symbol.span_start <= byte && byte < symbol.scope_end {
            let len = symbol.scope_end - symbol.span_start;
            if best.map(|(prev, _)| len < prev).unwrap_or(true) {
                best = Some((len, id));
            }
        } else if symbol.kind == KIND_VAR {
            idle_vars.push(id);
        } else {
            outside.push(id);
        }
    }
    if let Some((_, id)) = best {
        return ResolvedId::Unique(id);
    }
    if let Some(id) = container_choice(file, &outside, byte) {
        return id;
    }
    if outside.len() == 1 {
        return ResolvedId::Unique(outside[0]);
    }
    if !outside.is_empty() {
        return ResolvedId::Candidates(outside);
    }
    if idle_vars.len() == 1 {
        return ResolvedId::Unique(idle_vars[0]);
    }
    if idle_vars.is_empty() {
        ResolvedId::Candidates(Vec::new())
    } else {
        ResolvedId::Candidates(idle_vars)
    }
}

fn container_choice(file: &PackedFile, outside: &[u32], byte: u32) -> Option<ResolvedId> {
    let mut groups: Vec<(u32, u32, Vec<u32>)> = Vec::new();
    for &id in outside {
        let Some(container) = nearest_covering(file, file.symbols.get(id as usize)?.parent, byte)
        else {
            continue;
        };
        let len = {
            let symbol = &file.symbols[container as usize];
            symbol.span_end - symbol.span_start
        };
        if let Some(group) = groups.iter_mut().find(|group| group.0 == container) {
            group.2.push(id);
        } else {
            groups.push((container, len, vec![id]));
        }
    }
    let best = groups.iter().min_by_key(|group| group.1)?;
    if best.2.len() == 1 {
        Some(ResolvedId::Unique(best.2[0]))
    } else {
        Some(ResolvedId::Candidates(best.2.clone()))
    }
}

fn nearest_covering(file: &PackedFile, mut id: u32, byte: u32) -> Option<u32> {
    for _ in 0..64 {
        if id == NONE {
            return None;
        }
        let symbol = file.symbols.get(id as usize)?;
        if symbol.span_start <= byte && byte < symbol.span_end {
            return Some(id);
        }
        id = symbol.parent;
    }
    None
}
