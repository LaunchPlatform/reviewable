//! Packed file model and the queries the review UI needs.
//!
//! Line and column are not stored on each row. A newline table recovers them
//! from a byte offset. Read and write references are optional: a click can
//! resolve a name through the symbol table.

use std::collections::HashMap;
use std::fmt::Write;

/// Sentinel value representing an absent symbol or string table id.
pub const NONE: u32 = u32::MAX;

/// Converts a packed `u32` table index into a `usize`.
pub(crate) fn idx(id: u32) -> usize {
    usize::try_from(id).expect("reviewable requires at least 32-bit pointer width")
}

/// Function or method symbol kind.
pub const KIND_FN: u8 = 1;
/// Class symbol kind.
pub const KIND_CLASS: u8 = 2;
/// Struct symbol kind.
pub const KIND_STRUCT: u8 = 3;
/// Enum symbol kind.
pub const KIND_ENUM: u8 = 4;
/// Union symbol kind.
pub const KIND_UNION: u8 = 5;
/// Trait symbol kind.
pub const KIND_TRAIT: u8 = 6;
/// Implementation block symbol kind.
pub const KIND_IMPL: u8 = 7;
/// Type alias or named type symbol kind.
pub const KIND_TYPE: u8 = 8;
/// Interface symbol kind.
pub const KIND_IFACE: u8 = 9;
/// Module or namespace symbol kind.
pub const KIND_MOD: u8 = 10;
/// Constant or static item symbol kind.
pub const KIND_CONST: u8 = 11;
/// Struct/class field or enum variant symbol kind.
pub const KIND_FIELD: u8 = 12;
/// Variable or parameter binding symbol kind.
pub const KIND_VAR: u8 = 13;
/// Macro definition symbol kind.
pub const KIND_MACRO: u8 = 14;

/// Top-level or container-member item role.
pub const ROLE_ITEM: u8 = 0;
/// Method associated with a type or impl role.
pub const ROLE_METHOD: u8 = 1;
/// Nested function declared inside another function role.
pub const ROLE_NESTED: u8 = 2;
/// Anonymous closure or arrow function role.
pub const ROLE_CLOSURE: u8 = 3;
/// Function parameter binding role.
pub const ROLE_PARAM: u8 = 4;
/// Local variable binding role.
pub const ROLE_LOCAL: u8 = 5;
/// Enum variant role.
pub const ROLE_VARIANT: u8 = 6;
/// Static item role.
pub const ROLE_STATIC: u8 = 7;
/// Constructor method role.
pub const ROLE_CONSTRUCTOR: u8 = 8;
/// Synthetic Go receiver type placeholder role.
pub const ROLE_RECEIVER: u8 = 9;
/// A type parameter local to its declaration.
pub const ROLE_TYPE_PARAM: u8 = 10;
/// A label that must never become a variable reference.
pub const REF_LABEL: u8 = 7;

/// Direct call reference kind.
pub const REF_CALL: u8 = 1;
/// Type identifier reference kind.
pub const REF_TYPE: u8 = 2;
/// Assignment target write reference kind.
pub const REF_WRITE: u8 = 3;
/// Identifier read reference kind.
pub const REF_READ: u8 = 4;
/// Import path identifier reference kind.
pub const REF_IMPORT: u8 = 5;
/// A function name passed as a value (`any(name)`, a callback argument).
/// [`publish`] keeps this kind when the name resolves to a function, and when
/// a bare name is still unresolved so another file can supply the target. A
/// local that is not a function is dropped. The kind stays `value`, distinct
/// from [`REF_CALL`].
pub const REF_VALUE: u8 = 6;

/// Temporary during extraction. The language refines it to a call or read
/// once all local declarations are known.
pub(crate) const REF_IMPLICIT_CALL: u8 = 8;

/// A call whose callee is a bare name (`show()`).
pub const CALL_BARE: u8 = 0;
/// A call whose callee is a field or selector (`obj.show()`).
pub const CALL_METHOD: u8 = 1;
/// A path call (`Type::show()`, `super::show()`).
pub const CALL_SCOPED: u8 = 2;
/// A call the grammar cannot bind to one symbol. It never becomes an edge.
pub const CALL_DYNAMIC: u8 = 3;

/// Returns the short address/display tag for a `KIND_*` constant.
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

/// Returns the short display label for a `ROLE_*` constant.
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
        ROLE_TYPE_PARAM => "type parameter",
        _ => "?",
    }
}

/// Returns the short display label for a `REF_*` constant.
pub fn ref_name(kind: u8) -> &'static str {
    match kind {
        REF_CALL => "call",
        REF_TYPE => "type",
        REF_WRITE => "write",
        REF_READ => "read",
        REF_IMPORT => "import",
        REF_VALUE => "value",
        REF_LABEL => "label",
        _ => "?",
    }
}

/// One symbol row. The layout is 36 bytes: two kind bytes, a scope exclusion, then
/// eight `u32`s. Line and column stay on the newline table.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct PackedSym {
    /// Symbol kind tag (`KIND_*`).
    pub kind: u8,
    /// Symbol role tag (`ROLE_*`).
    pub role: u8,
    /// One-based index into [`PackedFile::excluded_scopes`], or zero for a continuous scope.
    pub exclusion: u16,
    /// Index into [`PackedFile::strings`] for the symbol display name.
    pub name: u32,
    /// Enclosing parent symbol id, or [`NONE`] at file scope.
    pub parent: u32,
    /// Byte offset of the symbol's identifying name token.
    pub name_byte: u32,
    /// Inclusive start byte offset of the symbol's syntax node.
    pub span_start: u32,
    /// Exclusive end byte offset of the symbol's syntax node.
    pub span_end: u32,
    /// First byte where uses can see this symbol. Rust pattern bindings
    /// become visible after their initializer, later than their name token.
    pub scope_start: u32,
    /// Exclusive byte where the name stops being visible.
    ///
    /// Equal to `span_end` for a function, type, or other nested syntax node.
    /// A binding keeps a short syntax span and a scope that runs to the end of
    /// its block, so later bindings overlap it.
    pub scope_end: u32,
    /// Exclusive end byte offset of the symbol signature (before any body).
    pub sig_end: u32,
}

impl PackedSym {
    pub(crate) fn visible_at(&self, file: &PackedFile, byte: u32) -> bool {
        self.in_scope(byte)
            && (self.exclusion == 0
                || file
                    .excluded_scopes
                    .get(usize::from(self.exclusion) - 1)
                    .is_some_and(|&(start, end)| !(start..end).contains(&byte)))
    }

    fn in_scope(&self, byte: u32) -> bool {
        (self.scope_start <= byte && byte < self.scope_end)
            || (self.span_start <= byte && byte < self.span_end)
    }
}

/// One reference row. The layout is 28 bytes. `target` is [`NONE`] until
/// resolution selects one symbol address. `form` is a [`CALL_BARE`] family
/// value. `qualifier` is a string id for the receiver or path, or [`NONE`].
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct PackedSite {
    /// Enclosing symbol id where this reference occurs, or [`NONE`].
    pub origin: u32,
    /// Index into [`PackedFile::strings`] for the referenced identifier.
    pub name: u32,
    /// Reference classification tag (`REF_*`).
    pub ref_kind: u8,
    /// Call shape tag (`CALL_*`).
    pub form: u8,
    /// Reserved alignment padding and internal resolution marker bytes.
    pub pad: [u8; 2],
    /// Inclusive start byte offset of the reference token.
    pub start: u32,
    /// Exclusive end byte offset of the reference token.
    pub end: u32,
    /// Resolved same-file target symbol id, or [`NONE`].
    pub target: u32,
    /// String table id for the receiver or path qualifier, or [`NONE`].
    pub qualifier: u32,
}

impl PackedSite {
    /// Preserve an explicit grammar decision, including a rejected bare-name fallback.
    pub fn constrained(&self) -> bool {
        self.pad[1] != 0
    }
    /// A tied call can offer choices but must never gain a unique edge.
    pub fn overloaded(&self) -> bool {
        self.pad[1] == 2
    }
    pub(crate) fn mark_overloaded(&mut self) {
        self.pad[1] = 2;
        self.target = NONE;
    }
    pub(crate) fn constrain(&mut self, target: u32) {
        self.pad[1] = 1;
        self.target = target;
    }
}

/// Packed, archive-friendly symbol, reference, and call-graph model for one source file.
#[derive(Clone, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct PackedFile {
    /// Interned identifier and qualifier strings.
    pub strings: Vec<String>,
    /// Extracted symbol table indexed by symbol id.
    pub symbols: Vec<PackedSym>,
    /// Extracted identifier, type, call, and import reference sites.
    pub sites: Vec<PackedSite>,
    /// `(name id, symbol id)` sorted by name id, then symbol id.
    pub by_name: Vec<(u32, u32)>,
    /// Symbol ids ordered by name byte, then id. A byte can hit a short list.
    pub by_name_byte: Vec<u32>,
    /// Symbol ids ordered by syntax span start. When two spans start together,
    /// the inner span (the one that ends sooner) is later.
    pub span_order: Vec<u32>,
    /// Start byte offset of each line in the source file.
    pub newlines: Vec<u32>,
    /// Total byte length of the source file.
    pub src_len: u32,
    /// Tightest syntax span covering each line, or [`NONE`].
    pub line_index: Vec<u32>,
    /// Flattened caller symbol ids grouped per symbol via [`Self::caller_range`].
    pub caller_ids: Vec<u32>,
    /// Two `u32`s per symbol: start and end into [`Self::caller_ids`].
    pub caller_range: Vec<u32>,
    /// Flattened callee symbol ids grouped per symbol via [`Self::callee_range`].
    pub callee_ids: Vec<u32>,
    /// Two `u32`s per symbol: start and end into [`Self::callee_ids`].
    pub callee_range: Vec<u32>,
    /// Sorted half-open spans of parsed identifiers and navigable path keywords.
    pub identifier_spans: Vec<(u32, u32)>,
    /// Documentation start, end and the documented function's syntax start byte.
    pub function_docs: Vec<(u32, u32, u32)>,
    /// Inclusive-exclusive byte spans of field and attribute names.
    pub field_spans: Vec<(u32, u32)>,
    /// Inclusive-exclusive byte spans of `obj.name(` callees.
    pub method_spans: Vec<(u32, u32)>,
    /// Ambiguous call byte and viable local symbol id, capped at nine per call.
    pub overloads: Vec<(u32, u32)>,
    /// Byte ranges where a binding is hidden, such as a guard failure branch.
    pub excluded_scopes: Vec<(u32, u32)>,
}

/// Returns whether `kind` opens a nested symbol container scope.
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

/// Computes the byte offset where each line starts in `src`.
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
pub fn line_col(src: &str, table: &[u32], byte: u32) -> (u32, u32) {
    let byte_usize = usize::try_from(byte).unwrap_or(src.len()).min(src.len());
    let index = table
        .partition_point(|start| *start <= byte)
        .saturating_sub(1);
    let start = usize::try_from(table.get(index).copied().unwrap_or(0)).unwrap_or(0);
    let start = start.min(byte_usize);
    let col = src
        .get(start..byte_usize)
        .map_or(0, |text| text.chars().count());
    (
        u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1),
        u32::try_from(col).unwrap_or(u32::MAX).saturating_add(1),
    )
}

/// Builds a [`PackedFile`] with all lookup tables populated from raw extraction output.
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

/// Indexes raw symbol and site tables into a [`PackedFile`] using a precomputed newline table.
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
        overloads: Vec::new(),
        identifier_spans: Vec::new(),
        function_docs: Vec::new(),
        excluded_scopes: Vec::new(),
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
        let a = &symbols[idx(left)];
        let b = &symbols[idx(right)];
        a.name_byte.cmp(&b.name_byte).then(left.cmp(&right))
    });
    ids
}

fn span_order_of(symbols: &[PackedSym]) -> Vec<u32> {
    let mut span_order: Vec<u32> = (0..symbols.len())
        .map(|index| u32::try_from(index).unwrap_or(NONE))
        .collect();
    span_order.sort_by(|&left, &right| {
        let a = &symbols[idx(left)];
        let b = &symbols[idx(right)];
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
    // Visit only whole lines inside each span. Iterating symbols in
    // declaration order preserves the first match on equal-length ties.
    for (id, symbol) in symbols.iter().enumerate() {
        let first = newlines.partition_point(|&start| start < symbol.span_start);
        for line in first..newlines.len() {
            let end = newlines.get(line + 1).copied().unwrap_or(src_len);
            if end > symbol.span_end {
                break;
            }
            if end <= newlines[line] {
                continue;
            }
            let prev = index[line];
            if prev == NONE || {
                let other = &symbols[idx(prev)];
                symbol.span_end - symbol.span_start < other.span_end - other.span_start
            } {
                index[line] = u32::try_from(id).unwrap_or(NONE);
            }
        }
    }
    index
}

/// Returns the innermost symbol whose syntax span covers `byte` using the span index.
pub fn innermost(file: &PackedFile, byte: u32) -> Option<u32> {
    let index = file
        .span_order
        .partition_point(|&id| file.symbols[idx(id)].span_start <= byte);
    if index == 0 {
        return None;
    }
    let mut id = file.span_order[index - 1];
    for _ in 0..64 {
        let symbol = &file.symbols[idx(id)];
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

/// Linear scan returning the tightest symbol whose syntax span covers `byte`.
pub fn innermost_linear(symbols: &[PackedSym], byte: u32) -> Option<u32> {
    innermost_linear_where(symbols, byte, |_| true)
}

/// Linear scan returning the tightest symbol matching `keep` whose syntax span covers `byte`.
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
            if best.is_none_or(|(prev, _)| len < prev) {
                best = Some((len, id));
            }
        }
    }
    best.map(|(_, id)| id)
}

/// Returns symbol ids sorted by `span_start` ascending, then `scope_end` descending.
pub fn scope_span_order(file: &PackedFile) -> Vec<u32> {
    let mut ids: Vec<u32> = (0..file.symbols.len())
        .map(|index| u32::try_from(index).unwrap_or(NONE))
        .collect();
    ids.sort_by(|&left, &right| {
        let a = &file.symbols[idx(left)];
        let b = &file.symbols[idx(right)];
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
    let index = order.partition_point(|&id| file.symbols[idx(id)].span_start <= byte);
    if index == 0 {
        return None;
    }
    let mut id = order[index - 1];
    for _ in 0..64 {
        if id == NONE || idx(id) >= file.symbols.len() {
            return None;
        }
        let symbol = &file.symbols[idx(id)];
        if symbol.visible_at(file, byte) {
            return Some(id);
        }
        id = symbol.parent;
    }
    None
}

/// Linear scan returning the tightest symbol whose lexical scope covers `byte`.
pub fn tightest_scope(file: &PackedFile, byte: u32) -> Option<u32> {
    let mut best: Option<(u32, u32)> = None;
    for (index, symbol) in file.symbols.iter().enumerate() {
        if symbol.visible_at(file, byte) {
            let len = symbol.scope_end - symbol.span_start;
            let id = u32::try_from(index).unwrap_or(NONE);
            if best.is_none_or(|(prev, _)| len < prev) {
                best = Some((len, id));
            }
        }
    }
    best.map(|(_, id)| id)
}

/// Returns the `(name_id, symbol_id)` slice matching string id `name`.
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

/// Formats the `#sym/...` address fragment for symbol `id` in `file`.
pub fn address(file: &PackedFile, id: u32) -> String {
    let mut parts = Vec::new();
    let mut cur = id;
    for _ in 0..64 {
        if cur == NONE || idx(cur) >= file.symbols.len() {
            break;
        }
        let symbol = &file.symbols[idx(cur)];
        let name = file
            .strings
            .get(idx(symbol.name))
            .map_or("_", String::as_str);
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
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}

/// Groups symbol ids by their interned string id.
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

/// Returns whether `site` is retained in the published file model.
pub fn kept_call_like(site: &PackedSite) -> bool {
    matches!(
        site.ref_kind,
        REF_CALL | REF_TYPE | REF_IMPORT | REF_VALUE | REF_READ | REF_WRITE | REF_LABEL
    )
}

/// Drop bare closures, resolve same-file targets, and fill caller and callee
/// slices. A read or write stays, with a target when one symbol wins. This is
/// the archived file model.
pub fn publish(file: PackedFile) -> PackedFile {
    let drop_closure = |symbol: &PackedSym| {
        symbol.kind == KIND_FN
            && symbol.role == ROLE_CLOSURE
            && file
                .strings
                .get(idx(symbol.name))
                .is_some_and(|name| name == "_")
    };
    let mut dropped = vec![false; file.symbols.len()];
    for (index, symbol) in file.symbols.iter().enumerate() {
        if drop_closure(symbol) {
            dropped[index] = true;
        }
    }
    if !dropped.contains(&true) {
        // Symbol IDs and all derived tables are already valid.
        let mut packed = file;
        packed.sites.retain(kept_call_like);
        link_targets(&mut packed);
        fill_calls(&mut packed);
        return packed;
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
        site.target = remap_parent(site.target, &file.symbols, &dropped, &new_id);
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
    packed.identifier_spans = file.identifier_spans;
    packed.function_docs = file.function_docs;
    packed.excluded_scopes = file.excluded_scopes;
    packed.overloads = file
        .overloads
        .into_iter()
        .map(|(byte, id)| (byte, new_id[idx(id)]))
        .collect();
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
        if file.sites[index].constrained() {
            continue;
        }
        let kind = file.sites[index].ref_kind;
        if kind == REF_TYPE {
            let site = file.sites[index];
            if let Some(id) =
                resolve_kept(file, site.name, site.start, |s| s.role == ROLE_TYPE_PARAM).unique()
            {
                file.sites[index].constrain(id);
                continue;
            }
        }
        if kind == REF_VALUE {
            if !link_function_value(file, index) {
                file.sites[index].ref_kind = 0;
            }
            continue;
        }
        let target = if kind == REF_CALL {
            resolve_call_site(file, index).unique()
        } else if kind == REF_READ || kind == REF_WRITE {
            link_name_use(file, index)
        } else {
            let name = file.sites[index].name;
            let byte = file.sites[index].start;
            resolve_kept(file, name, byte, |sym| {
                sym.kind != KIND_VAR && sym.kind != KIND_FIELD
            })
            .unique()
        };
        file.sites[index].target = target.unwrap_or(NONE);
    }
    file.sites.retain(|site| site.ref_kind != 0);
}

/// A bare value resolves like any other name: a local binding wins, and the
/// edge exists only when that binding is a function. A unique local that is
/// not a function stays a read, so the use is known and it is not a call.
/// An unresolved bare name stays a value use so a unique function in another
/// file can still be the target. Several same-file functions stay unresolved.
/// A qualified path already chose its target. It does not fall back to another
/// function with the same display name. A kept function value stays
/// [`REF_VALUE`], not [`REF_CALL`].
/// A read or write of a name. A dotted field binds only when this file has one
/// field of that name. Several fields stay unresolved. A value use does not
/// bind to a field.
fn link_name_use(file: &PackedFile, index: usize) -> Option<u32> {
    let site = file.sites.get(index).copied()?;
    if span_covers(&file.field_spans, site.start) {
        return sole_kind(file, site.name, KIND_FIELD);
    }
    resolve_kept(file, site.name, site.start, |symbol| {
        symbol.kind != KIND_FIELD && symbol.role != ROLE_TYPE_PARAM
    })
    .unique()
}

fn span_covers(spans: &[(u32, u32)], byte: u32) -> bool {
    spans
        .iter()
        .any(|(start, end)| *start <= byte && byte < *end)
}

fn sole_kind(file: &PackedFile, name: u32, kind: u8) -> Option<u32> {
    let mut hits = name_hits(file, name)
        .iter()
        .filter(|&&(_, id)| file.symbols[idx(id)].kind == kind);
    let &(_, first) = hits.next()?;
    hits.next().is_none().then_some(first)
}

fn link_function_value(file: &mut PackedFile, index: usize) -> bool {
    let site = file.sites[index];
    if site.form == CALL_SCOPED {
        // Keep the site even if this blob cannot resolve it. The project
        // module walk can bind a callback in another file or an enum variant.
        // Tree resolution forbids a bare-name fallback for scoped values.
        return true;
    }
    match resolve_kept(file, site.name, site.start, |sym| {
        sym.role != ROLE_TYPE_PARAM
    }) {
        ResolvedId::Unique(id)
            if file
                .symbols
                .get(idx(id))
                .is_some_and(|symbol| symbol.kind == KIND_FN) =>
        {
            file.sites[index].target = id;
            true
        }
        ResolvedId::Unique(id) => {
            file.sites[index].target = id;
            file.sites[index].ref_kind = REF_READ;
            true
        }
        ResolvedId::Candidates(ids) if ids.is_empty() => {
            file.sites[index].target = NONE;
            true
        }
        ResolvedId::Candidates(_) => false,
    }
}

/// Function named `name` under the path `qualifiers`, at a use at `byte`.
///
/// The qualifiers are container names (`module`, or `module` then `nested`).
/// One function under that path is the target. Several stay unresolved, so a
/// same-named function outside the path is not selected.
pub(crate) fn resolve_qualified_fn(
    symbols: &[PackedSym],
    qualifiers: &[u32],
    name: u32,
    byte: u32,
) -> Option<u32> {
    let (first, rest) = qualifiers.split_first()?;
    let mut containers = containers_named(symbols, *first, byte);
    if containers.is_empty() {
        return None;
    }
    for segment in rest {
        let mut next = Vec::new();
        for parent in &containers {
            next.extend(children(symbols, *parent, *segment, |symbol| {
                is_path_container(symbol.kind)
            }));
        }
        if next.is_empty() {
            return None;
        }
        containers = next;
    }
    let mut functions = Vec::new();
    for parent in containers {
        functions.extend(children(symbols, parent, name, |symbol| {
            symbol.kind == KIND_FN
        }));
    }
    if functions.len() == 1 {
        functions.pop()
    } else {
        None
    }
}

fn is_path_container(kind: u8) -> bool {
    matches!(
        kind,
        KIND_MOD
            | KIND_STRUCT
            | KIND_ENUM
            | KIND_UNION
            | KIND_TRAIT
            | KIND_IMPL
            | KIND_TYPE
            | KIND_CLASS
            | KIND_IFACE
    )
}

fn containers_named(symbols: &[PackedSym], name: u32, byte: u32) -> Vec<u32> {
    let mut covering: Option<(u32, u32)> = None;
    let mut outside = Vec::new();
    for (index, symbol) in symbols.iter().enumerate() {
        if symbol.name != name || !is_path_container(symbol.kind) {
            continue;
        }
        let id = u32::try_from(index).unwrap_or(NONE);
        if symbol.in_scope(byte) {
            let len = symbol.scope_end.saturating_sub(symbol.span_start);
            if covering.is_none_or(|(prev, _)| len < prev) {
                covering = Some((len, id));
            }
        } else {
            outside.push(id);
        }
    }
    if let Some((_, id)) = covering {
        return vec![id];
    }
    match container_choice(symbols, &outside, byte) {
        Some(ResolvedId::Unique(id)) => vec![id],
        Some(ResolvedId::Candidates(ids)) if !ids.is_empty() => ids,
        _ => outside,
    }
}

fn children(
    symbols: &[PackedSym],
    parent: u32,
    name: u32,
    keep: impl Fn(&PackedSym) -> bool,
) -> Vec<u32> {
    symbols
        .iter()
        .enumerate()
        .filter(|(_, symbol)| symbol.parent == parent && symbol.name == name && keep(symbol))
        .map(|(index, _)| u32::try_from(index).unwrap_or(NONE))
        .collect()
}

/// Same-file resolution for one call site.
///
/// A direct call binds only when one symbol address wins. Several overloads
/// stay a candidate list. A method call on an unknown receiver, a dynamic
/// call, and a name hidden by a local stay unresolved. They do not attach to
/// another symbol that happens to use the same display name. A `self` call
/// binds to the one method of that name on the same type, including a method
/// declared in another impl block.
pub fn resolve_call_site(file: &PackedFile, index: usize) -> ResolvedId {
    let Some(site) = file.sites.get(index).copied() else {
        return ResolvedId::Candidates(Vec::new());
    };
    if site.ref_kind != REF_CALL {
        return ResolvedId::Candidates(Vec::new());
    }
    // A qualified value pass already selected one symbol address. Re-resolving
    // by display name would attach it to a different function.
    if site.target != NONE {
        return ResolvedId::Unique(site.target);
    }
    if site.constrained() {
        return ResolvedId::Candidates(Vec::new());
    }
    match site.form {
        CALL_DYNAMIC => ResolvedId::Candidates(Vec::new()),
        CALL_METHOD => resolve_method_call(file, &site),
        CALL_SCOPED => resolve_scoped_call(file, &site),
        _ => resolve_bare_call(file, &site),
    }
}

/// Enclosing type name when `self` / `this` / the receiver parameter is the
/// qualifier. Empty when the receiver is some other value.
pub fn call_owner(file: &PackedFile, site: &PackedSite) -> String {
    let qualifier = site_string(file, site.qualifier);
    let receiver = is_method_receiver(qualifier) || receiver_param_is(file, site.origin, qualifier);
    if site.form == CALL_METHOD && receiver
        || site.form == CALL_SCOPED && is_receiver_word(qualifier)
    {
        return enclosing_type_name(file, site.origin)
            .map(|name| implemented_type(&name).to_owned())
            .unwrap_or_default();
    }
    if site.form == CALL_METHOD && type_ids_named(file, qualifier).len() == 1 {
        return qualifier.to_owned();
    }
    String::new()
}

fn resolve_bare_call(file: &PackedFile, site: &PackedSite) -> ResolvedId {
    // Java can invoke a method without a receiver even when a local has
    // the same name. Only bypass shadowing for grammar-marked bare methods.
    if !(site.form == CALL_BARE && span_covers(&file.method_spans, site.start))
        && value_hides(file, site.name, site.start)
    {
        return ResolvedId::Candidates(Vec::new());
    }
    let resolved = resolve_kept(file, site.name, site.start, |sym| sym.kind == KIND_FN);
    let resolved = drop_methods_outside(file, site.start, resolved);
    bare_in_scope(file, site.start, resolved)
}

/// A tie between a root function and one nested in another module is not a
/// merge. The call keeps the function whose container covers this byte.
fn bare_in_scope(file: &PackedFile, byte: u32, resolved: ResolvedId) -> ResolvedId {
    let ResolvedId::Candidates(ids) = resolved else {
        return resolved;
    };
    let ids: Vec<u32> = ids
        .into_iter()
        .filter(|id| visible_here(file, *id, byte))
        .collect();
    if ids.len() == 1 {
        ResolvedId::Unique(ids[0])
    } else {
        ResolvedId::Candidates(ids)
    }
}

fn visible_here(file: &PackedFile, id: u32, byte: u32) -> bool {
    let Some(symbol) = file.symbols.get(idx(id)) else {
        return false;
    };
    if symbol.visible_at(file, byte) {
        return true;
    }
    let Some(parent) = file.symbols.get(idx(symbol.parent)) else {
        return true;
    };
    if parent.kind == KIND_MOD || is_type_kind(parent.kind) {
        return parent.span_start <= byte && byte < parent.span_end;
    }
    false
}

fn resolve_method_call(file: &PackedFile, site: &PackedSite) -> ResolvedId {
    let qualifier = site_string(file, site.qualifier);
    if is_method_receiver(qualifier) || receiver_param_is(file, site.origin, qualifier) {
        let Some(type_id) = enclosing_type(file, site.origin) else {
            return ResolvedId::Candidates(Vec::new());
        };
        return methods_of(file, &type_scope(file, type_id), site.name);
    }
    let types = type_ids_named(file, qualifier);
    if types.len() == 1 {
        return methods_of(file, &types, site.name);
    }
    ResolvedId::Candidates(Vec::new())
}

fn resolve_scoped_call(file: &PackedFile, site: &PackedSite) -> ResolvedId {
    let qualifier = site_string(file, site.qualifier);
    if is_receiver_word(qualifier) {
        let Some(type_id) = enclosing_type(file, site.origin) else {
            return ResolvedId::Candidates(Vec::new());
        };
        return methods_of(file, &type_scope(file, type_id), site.name);
    }
    let types = type_ids_named(file, qualifier);
    if !types.is_empty() {
        return methods_of(file, &types, site.name);
    }
    resolve_bare_call(file, site)
}

/// Whether a local value shadows a bare call at this byte, including calls
/// whose imported target can only be identified in the project index.
pub fn value_hides(file: &PackedFile, name: u32, byte: u32) -> bool {
    // Only a local whose scope covers this byte hides the call. A `let show`
    // in another function is a different symbol, not a reason to drop every
    // `show()` in the file.
    name_hits(file, name).iter().any(|&(_, id)| {
        let Some(symbol) = file.symbols.get(idx(id)) else {
            return false;
        };
        symbol.kind == KIND_VAR && symbol.role != ROLE_TYPE_PARAM && symbol.visible_at(file, byte)
    })
}

fn drop_methods_outside(file: &PackedFile, byte: u32, resolved: ResolvedId) -> ResolvedId {
    let keep = |id: u32| !method_outside_type(file, id, byte);
    match resolved {
        ResolvedId::Unique(id) if keep(id) => ResolvedId::Unique(id),
        ResolvedId::Unique(_) => ResolvedId::Candidates(Vec::new()),
        ResolvedId::Candidates(ids) => {
            let ids: Vec<u32> = ids.into_iter().filter(|id| keep(*id)).collect();
            if ids.len() == 1 {
                ResolvedId::Unique(ids[0])
            } else {
                ResolvedId::Candidates(ids)
            }
        }
    }
}

fn method_outside_type(file: &PackedFile, id: u32, byte: u32) -> bool {
    let Some(symbol) = file.symbols.get(idx(id)) else {
        return false;
    };
    if symbol.role != ROLE_METHOD {
        return false;
    }
    let Some(parent) = file.symbols.get(idx(symbol.parent)) else {
        return true;
    };
    if !is_type_kind(parent.kind) {
        return false;
    }
    !(parent.span_start <= byte && byte < parent.span_end)
}

/// The type an impl block is for. `Trait for Type` is `Type`. An inherent impl
/// is already the type. Other labels stay as written.
pub(crate) fn implemented_type(label: &str) -> &str {
    label.rsplit_once(" for ").map_or(label, |(_, ty)| ty)
}

/// The bare type name a `self` call matches across impl blocks.
///
/// `Trait for Type` is `Type`. A reference, a lifetime, generic arguments, and
/// the module path are dropped, so `impl super::App` in one module and
/// `impl crate::ui::App<T>` in another are the same type. Two different types
/// with one name share the key. The caller then sees two methods and leaves
/// the call unresolved.
pub(crate) fn type_key(label: &str) -> &str {
    let mut ty = implemented_type(label).trim();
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

/// The text `encode_name` encoded.
pub(crate) fn decode_name(encoded: &str) -> String {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = bytes
            .get(index + 1..index + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[index], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                index += 3;
            }
            (byte, _) => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Impl blocks of the same type as `type_id`, or just that symbol.
///
/// Rust methods live on the impl, not on the struct. `self.method(` inside
/// `impl Trait for Type` still names a method declared in `impl Type`.
fn type_scope(file: &PackedFile, type_id: u32) -> Vec<u32> {
    let Some(symbol) = file.symbols.get(idx(type_id)) else {
        return Vec::new();
    };
    if symbol.kind != KIND_IMPL {
        return vec![type_id];
    }
    let ty = type_key(site_string(file, symbol.name)).to_owned();
    if ty.is_empty() {
        return vec![type_id];
    }
    let mut ids = Vec::new();
    for (index, other) in file.symbols.iter().enumerate() {
        if other.kind != KIND_IMPL {
            continue;
        }
        if type_key(site_string(file, other.name)) == ty {
            ids.push(u32::try_from(index).unwrap_or(NONE));
        }
    }
    if ids.is_empty() { vec![type_id] } else { ids }
}

fn methods_of(file: &PackedFile, types: &[u32], name: u32) -> ResolvedId {
    let mut hits = Vec::new();
    for &(_, id) in name_hits(file, name) {
        let symbol = &file.symbols[idx(id)];
        if symbol.kind == KIND_FN && types.contains(&symbol.parent) {
            hits.push(id);
        }
    }
    if hits.len() == 1 {
        ResolvedId::Unique(hits[0])
    } else {
        ResolvedId::Candidates(hits)
    }
}

fn type_ids_named(file: &PackedFile, name: &str) -> Vec<u32> {
    if name.is_empty() {
        return Vec::new();
    }
    file.symbols
        .iter()
        .enumerate()
        .filter(|(_, symbol)| is_type_kind(symbol.kind) && site_string(file, symbol.name) == name)
        .map(|(index, _)| u32::try_from(index).unwrap_or(NONE))
        .collect()
}

fn enclosing_type(file: &PackedFile, mut id: u32) -> Option<u32> {
    for _ in 0..64 {
        if id == NONE {
            return None;
        }
        let symbol = file.symbols.get(idx(id))?;
        if is_type_kind(symbol.kind) {
            return Some(id);
        }
        if symbol.parent == id {
            return None;
        }
        id = symbol.parent;
    }
    None
}

fn enclosing_type_name(file: &PackedFile, id: u32) -> Option<String> {
    let type_id = enclosing_type(file, id)?;
    let symbol = file.symbols.get(idx(type_id))?;
    let name = site_string(file, symbol.name);
    if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    }
}

fn receiver_param_is(file: &PackedFile, fn_id: u32, qualifier: &str) -> bool {
    if qualifier.is_empty() {
        return false;
    }
    let Some(method) = file.symbols.get(idx(fn_id)) else {
        return false;
    };
    if method.role != ROLE_METHOD {
        return false;
    }
    // Rust impls and traits have a dedicated self token, as do Swift
    // extensions. Their first ordinary parameter is never the receiver.
    if file
        .symbols
        .get(idx(method.parent))
        .is_some_and(|parent| matches!(parent.kind, KIND_IMPL | KIND_TRAIT))
    {
        return false;
    }
    let mut best: Option<(u32, &str)> = None;
    for symbol in &file.symbols {
        if symbol.parent != fn_id || symbol.kind != KIND_VAR || symbol.role != ROLE_PARAM {
            continue;
        }
        if symbol.name_byte >= method.sig_end {
            continue;
        }
        let name = site_string(file, symbol.name);
        if best.is_none_or(|(byte, _)| symbol.name_byte < byte) {
            best = Some((symbol.name_byte, name));
        }
    }
    best.is_some_and(|(_, name)| name == qualifier)
}

fn is_receiver_word(name: &str) -> bool {
    matches!(name, "self" | "Self" | "this" | "cls" | "me")
}

/// `super.method()` is a receiver. `super::name()` is a path, so that word is
/// not a scoped-path receiver.
fn is_method_receiver(name: &str) -> bool {
    name == "super" || is_receiver_word(name)
}

fn is_type_kind(kind: u8) -> bool {
    matches!(
        kind,
        KIND_CLASS
            | KIND_STRUCT
            | KIND_ENUM
            | KIND_UNION
            | KIND_TRAIT
            | KIND_IMPL
            | KIND_TYPE
            | KIND_IFACE
    )
}

fn site_string(file: &PackedFile, id: u32) -> &str {
    file.strings.get(idx(id)).map_or("", String::as_str)
}

fn fill_calls(file: &mut PackedFile) {
    let mut callers: Vec<Vec<u32>> = vec![Vec::new(); file.symbols.len()];
    let mut outgoing: Vec<Vec<u32>> = vec![Vec::new(); file.symbols.len()];
    for site in &file.sites {
        if !matches!(site.ref_kind, REF_CALL | REF_VALUE)
            || site.target == NONE
            || site.origin == NONE
        {
            continue;
        }
        let Some(origin) = file.symbols.get(idx(site.origin)) else {
            continue;
        };
        let Some(target) = file.symbols.get(idx(site.target)) else {
            continue;
        };
        if origin.kind != KIND_FN || target.kind != KIND_FN {
            continue;
        }
        let list = &mut callers[idx(site.target)];
        if !list.contains(&site.origin) {
            list.push(site.origin);
        }
        let list = &mut outgoing[idx(site.origin)];
        if !list.contains(&site.target) {
            list.push(site.target);
        }
    }
    pack_ranges(&mut file.caller_ids, &mut file.caller_range, &callers);
    pack_ranges(&mut file.callee_ids, &mut file.callee_range, &outgoing);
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
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolvedId {
    /// Resolution uniquely identified a single symbol id.
    Unique(u32),
    /// Resolution produced zero or multiple candidate symbol ids.
    Candidates(Vec<u32>),
}

impl ResolvedId {
    /// Unwraps a unique symbol id, including a single-element candidate list.
    pub fn unique(self) -> Option<u32> {
        match self {
            Self::Unique(id) => Some(id),
            Self::Candidates(ids) if ids.len() == 1 => ids.into_iter().next(),
            Self::Candidates(_) => None,
        }
    }

    /// Returns whether this resolution is [`ResolvedId::Unique`].
    pub fn is_unique(&self) -> bool {
        matches!(self, Self::Unique(_))
    }
}

/// Resolves `name` at `byte` among symbols accepted by `keep`.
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
        let Some(symbol) = file.symbols.get(idx(id)) else {
            continue;
        };
        if !keep(symbol) {
            continue;
        }
        if symbol.visible_at(file, byte) {
            let len = symbol.scope_end - symbol.span_start;
            if best.is_none_or(|(prev, _)| len < prev) {
                best = Some((len, id));
            }
        } else if symbol.kind == KIND_VAR {
            // A scoped pattern cannot be a fallback outside its visibility range.
            if symbol.scope_start == symbol.span_start && symbol.role != ROLE_TYPE_PARAM {
                idle_vars.push(id);
            }
        } else {
            outside.push(id);
        }
    }
    if let Some((_, id)) = best {
        return ResolvedId::Unique(id);
    }
    if let Some(id) = container_choice(&file.symbols, &outside, byte) {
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

fn container_choice(symbols: &[PackedSym], outside: &[u32], byte: u32) -> Option<ResolvedId> {
    let mut groups: Vec<(u32, u32, Vec<u32>)> = Vec::new();
    for &id in outside {
        let Some(container) = nearest_covering(symbols, symbols.get(idx(id))?.parent, byte) else {
            continue;
        };
        let len = {
            let symbol = &symbols[idx(container)];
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

fn nearest_covering(symbols: &[PackedSym], mut id: u32, byte: u32) -> Option<u32> {
    for _ in 0..64 {
        if id == NONE {
            return None;
        }
        let symbol = symbols.get(idx(id))?;
        if symbol.span_start <= byte && byte < symbol.span_end {
            return Some(id);
        }
        id = symbol.parent;
    }
    None
}
