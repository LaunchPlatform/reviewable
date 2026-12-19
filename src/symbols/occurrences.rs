//! Occurrences of one resolved symbol inside the file that is open.
//!
//! A mark is a name the index already tied to that symbol: the definition's
//! name span, a reference whose target is that symbol, or a cross-file call
//! the tree resolved to it. A doc comment is the exception. An identifier in
//! the doc comment of a function is that function's parameter or binding when
//! the function has exactly one of that name. An unresolved name is left
//! alone. Identical spellings are not a search.

use reviewable_model::KIND_FN;
use reviewable_model::KIND_VAR;
use reviewable_model::PackedFile;
use reviewable_model::model::PackedSite;
use reviewable_model::model::REF_CALL;
use reviewable_model::model::REF_READ;
use reviewable_model::model::REF_VALUE;
use reviewable_model::model::REF_WRITE;

use super::NameRole;
use super::Symbol;
use super::SymbolIndex;
use super::call_targets_symbol;
use super::packed::byte_for;
use super::packed::line_limit;
use super::packed::line_of_byte;
use super::packed::line_start;
use super::packed::span_hit;
use super::packed::string_id;

/// One name in the open file, in char columns on a 1-based line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SymbolMark {
    pub(crate) line: u32,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

impl SymbolIndex {
    /// Source line `line` (1-based), without the trailing newline.
    pub(crate) fn line_text(&self, path: &str, line: u32) -> Option<&str> {
        let file = self.files.get(*self.file_at.get(path)?)?;
        let start = usize::try_from(line_start(&file.model, line)).unwrap_or(0);
        let mut end = usize::try_from(line_limit(&file.model, line)).unwrap_or(file.source.len());
        end = end.min(file.source.len());
        if start > end || !file.source.is_char_boundary(start) {
            return None;
        }
        while end > start && !file.source.is_char_boundary(end) {
            end -= 1;
        }
        Some(file.source[start..end].trim_end_matches(['\r', '\n']))
    }

    /// Use the identifying token, which can occur after the first line of a declaration.
    pub(crate) fn definition_mark(&self, address: &str) -> Option<SymbolMark> {
        let index = self.symbol_index_by_address(address)?;
        let symbol = self.symbols.get(index)?;
        let &(file_id, id) = self.origin.get(index)?;
        let file = self.files.get(crate::idx(file_id))?;
        let (start, end) = name_range(&file.model, id)?;
        mark_on_line(&file.source, &file.model, start, end, &symbol.name)
    }

    pub(crate) fn source_blob_id(&self, path: &str) -> Option<&str> {
        Some(&self.files.get(*self.file_at.get(path)?)?.blob_id)
    }

    /// Names in `path` that are the same symbol as the name at `byte_col`.
    ///
    /// `byte_col` is the byte offset of the name on that line. Empty when the
    /// name does not resolve to one symbol.
    pub(crate) fn occurrence_marks(
        &self,
        path: &str,
        line: u32,
        byte_col: u32,
        name: &str,
    ) -> Vec<SymbolMark> {
        let Some(symbol_index) = self.hovered_symbol(path, line, byte_col, name) else {
            return Vec::new();
        };
        self.marks_of(path, symbol_index, name)
    }

    /// Address of the one symbol at this name. Empty when it does not resolve.
    pub(crate) fn symbol_address(
        &self,
        path: &str,
        line: u32,
        byte_col: u32,
        name: &str,
    ) -> Option<String> {
        let symbol_index = self.hovered_symbol(path, line, byte_col, name)?;
        let address = self.symbols.get(symbol_index)?.address.as_str();
        if address.is_empty() {
            None
        } else {
            Some(address.to_owned())
        }
    }

    /// Every name of `address` in `path`. Empty when that symbol is not in the file.
    pub(crate) fn marks_for_address(&self, path: &str, address: &str) -> Vec<SymbolMark> {
        if address.is_empty() {
            return Vec::new();
        }
        let Some(symbol_index) = self.symbols.iter().position(|item| item.address == address)
        else {
            return Vec::new();
        };
        let name = self.symbols[symbol_index].name.clone();
        self.marks_of(path, symbol_index, &name)
    }

    fn marks_of(&self, path: &str, symbol_index: usize, name: &str) -> Vec<SymbolMark> {
        let sole_field = self.sole_indexed_field(name);
        let symbol = &self.symbols[symbol_index];
        if symbol.address.is_empty() {
            return Vec::new();
        }
        let Some(&file_index) = self.file_at.get(path) else {
            return Vec::new();
        };
        let Some(file) = self.files.get(file_index) else {
            return Vec::new();
        };
        let mut ranges = Vec::new();
        if symbol.path == path
            && let Some((origin_file, packed_id)) = self.origin.get(symbol_index).copied()
            && crate::idx(origin_file) == file_index
            && let Some(range) = name_range(&file.model, packed_id)
        {
            ranges.push(range);
        }
        // A field read in this file stays unbound when the declaration is
        // elsewhere. It still belongs to the one field of that name.
        for site in &file.model.sites {
            // Project resolution below supersedes the blob's local guess.
            if matches!(site.ref_kind, REF_CALL | REF_VALUE) {
                continue;
            }
            if site.target == reviewable_model::NONE {
                if sole_field == Some(symbol_index) && unbound_field_use(&file.model, site, name) {
                    ranges.push((site.start, site.end));
                }
                continue;
            }
            let Some(hit) = self.symbol_in(file_index, site.target) else {
                continue;
            };
            if hit.address == symbol.address {
                ranges.push((site.start, site.end));
            }
        }
        self.project_calls(path, symbol, &mut ranges);
        ranges.sort_unstable();
        ranges.dedup();
        let mut marks = Vec::new();
        for (start, end) in ranges {
            if let Some(mark) = mark_on_line(&file.source, &file.model, start, end, name) {
                marks.push(mark);
            }
        }
        marks.sort_by_key(|mark| (mark.line, mark.start, mark.end));
        marks.dedup();
        marks
    }

    /// The one indexed field of `name`. Several fields, or none, are absent.
    fn sole_indexed_field(&self, name: &str) -> Option<usize> {
        let mut found = None;
        for (index, symbol) in self.symbols.iter().enumerate() {
            if symbol.name != name || !symbol.is_field() {
                continue;
            }
            if found.is_some() {
                return None;
            }
            found = Some(index);
        }
        found
    }

    pub(super) fn hovered_symbol(
        &self,
        path: &str,
        line: u32,
        byte_col: u32,
        name: &str,
    ) -> Option<usize> {
        let file_index = *self.file_at.get(path)?;
        let file = self.files.get(file_index)?;
        let byte = byte_for(&file.model, Some(line), Some(byte_col));
        match defined_at(&file.model, byte, name) {
            Defined::One(id) => {
                return self.symbol_position(u32::try_from(file_index).ok()?, id);
            }
            Defined::Many => return None,
            Defined::None => {}
        }
        // A string or a comment is not a name the index tied to a symbol. The
        // byte can still fall inside a binding's scope, and a file-wide
        // fallback would paint a different binding that only shares the spelling.
        match source_at(&file.source, byte) {
            SourceAt::String | SourceAt::PlainComment => return None,
            SourceAt::OuterDoc { end } => {
                return self.doc_binding(
                    file_index,
                    DocAttachment::Outer { comment_end: end },
                    name,
                );
            }
            SourceAt::InnerDoc => {
                return self.doc_binding(file_index, DocAttachment::Inner { byte }, name);
            }
            SourceAt::Code => {}
        }
        let resolved = self.resolve_at_byte(name, path, line, byte_col)?;
        if !resolved.unique {
            return None;
        }
        // Several fields of this name in the open file are not one symbol.
        // A file that declares none still is, when resolution found one field.
        if self.role_at(path, line, byte_col) == NameRole::Field
            && repeated_field(&file.model, name)
        {
            return None;
        }
        self.symbols
            .iter()
            .position(|item| item.address == resolved.best.address)
    }

    /// The one parameter or other binding of the function this doc comment documents.
    ///
    /// [`DocAttachment::Inner`] (`//!` / `/*!`) belongs to the enclosing function.
    /// [`DocAttachment::Outer`] belongs to the next item. Zero matches, or two
    /// bindings with the same name, stay unresolved.
    fn doc_binding(
        &self,
        file_index: usize,
        attachment: DocAttachment,
        name: &str,
    ) -> Option<usize> {
        let file = self.files.get(file_index)?;
        let fn_id = match attachment {
            DocAttachment::Inner { byte } => tightest_fn(&file.model, byte)?,
            DocAttachment::Outer { comment_end } => {
                documented_fn(&file.model, &file.source, comment_end)?
            }
        };
        let name_id = string_id(&file.model, name)?;
        let mut found = None;
        for (index, symbol) in file.model.symbols.iter().enumerate() {
            if symbol.parent != fn_id || symbol.kind != KIND_VAR || symbol.name != name_id {
                continue;
            }
            if found.is_some() {
                return None;
            }
            found = u32::try_from(index).ok();
        }
        self.symbol_position(u32::try_from(file_index).ok()?, found?)
    }

    fn project_calls(&self, path: &str, symbol: &Symbol, ranges: &mut Vec<(u32, u32)>) {
        for call in &self.tree.calls {
            let Some(call_path) = self.tree.paths.get(crate::idx(call.path_index)) else {
                continue;
            };
            if call_path != path || !call_targets_symbol(&call.target, symbol) {
                continue;
            }
            ranges.push((call.start, call.end));
        }
    }
}

#[derive(Clone, Copy)]
enum DocAttachment {
    Inner { byte: u32 },
    Outer { comment_end: usize },
}

enum Defined {
    None,
    One(u32),
    Many,
}

fn defined_at(file: &PackedFile, byte: u32, name: &str) -> Defined {
    let Some(name_id) = string_id(file, name) else {
        return Defined::None;
    };
    let mut hits = Vec::new();
    for (index, symbol) in file.symbols.iter().enumerate() {
        if symbol.name != name_id {
            continue;
        }
        let Some((start, end)) = name_range(file, u32::try_from(index).unwrap_or(u32::MAX)) else {
            continue;
        };
        if start <= byte && byte < end {
            hits.push(u32::try_from(index).unwrap_or(u32::MAX));
        }
    }
    match hits.len() {
        0 => Defined::None,
        1 => Defined::One(hits[0]),
        _ => Defined::Many,
    }
}

fn repeated_field(file: &PackedFile, name: &str) -> bool {
    let Some(name_id) = string_id(file, name) else {
        return false;
    };
    file.symbols
        .iter()
        .filter(|symbol| symbol.name == name_id && symbol.kind == reviewable_model::KIND_FIELD)
        .nth(1)
        .is_some()
}

fn unbound_field_use(file: &PackedFile, site: &PackedSite, name: &str) -> bool {
    if !matches!(site.ref_kind, REF_READ | REF_WRITE) {
        return false;
    }
    if !span_hit(&file.field_spans, site.start) {
        return false;
    }
    file.strings
        .get(crate::idx(site.name))
        .is_some_and(|text| text == name)
}

fn name_range(file: &PackedFile, id: u32) -> Option<(u32, u32)> {
    let symbol = file.symbols.get(crate::idx(id))?;
    let name = file.strings.get(crate::idx(symbol.name))?;
    let end = symbol
        .name_byte
        .saturating_add(u32::try_from(name.len()).unwrap_or(0));
    (end > symbol.name_byte).then_some((symbol.name_byte, end))
}

fn mark_on_line(
    source: &str,
    file: &PackedFile,
    start: u32,
    end: u32,
    name: &str,
) -> Option<SymbolMark> {
    if end <= start {
        return None;
    }
    let start_usize = usize::try_from(start).ok()?;
    let end_usize = usize::try_from(end).ok()?;
    if end_usize > source.len()
        || !source.is_char_boundary(start_usize)
        || !source.is_char_boundary(end_usize)
    {
        return None;
    }
    if &source[start_usize..end_usize] != name {
        return None;
    }
    let line = line_of_byte(file, start);
    let last = end.saturating_sub(1);
    if line_of_byte(file, last) != line {
        return None;
    }
    let line_at = usize::try_from(line_start(file, line)).unwrap_or(0);
    if line_at > start_usize || !source.is_char_boundary(line_at) {
        return None;
    }
    let char_start = source[line_at..start_usize].chars().count();
    let char_end = char_start + name.chars().count();
    Some(SymbolMark {
        line,
        start: char_start,
        end: char_end,
    })
}

pub(super) enum SourceAt {
    Code,
    String,
    PlainComment,
    /// `///` or `/**`, not `////` or `/***`. `end` is the byte after this comment.
    OuterDoc {
        end: usize,
    },
    /// `//!` or `/*!`.
    InnerDoc,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CommentKind {
    Plain,
    Outer,
    Inner,
}

pub(super) fn source_at(source: &str, byte: u32) -> SourceAt {
    let Some(at) = usize::try_from(byte).ok() else {
        return SourceAt::Code;
    };
    if at >= source.len() {
        return SourceAt::Code;
    }
    let bytes = source.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() && index <= at {
        if let Some(end) = string_end(source, index) {
            if index <= at && at < end {
                return SourceAt::String;
            }
            index = advance(index, end);
            continue;
        }
        if let Some((kind, end)) = comment_at(bytes, index) {
            if index <= at && at < end {
                return match kind {
                    CommentKind::Plain => SourceAt::PlainComment,
                    CommentKind::Outer => SourceAt::OuterDoc { end },
                    CommentKind::Inner => SourceAt::InnerDoc,
                };
            }
            index = advance(index, end);
            continue;
        }
        if index == at {
            return SourceAt::Code;
        }
        index += 1;
    }
    SourceAt::Code
}

fn advance(index: usize, end: usize) -> usize {
    if end > index { end } else { index + 1 }
}

/// The function an outer doc comment documents.
///
/// The comment applies to the next item, skipping blank lines, attributes,
/// and plain comments the way rustc attaches the comment. The item byte has
/// to land on that function, so a doc comment inside a body does not attach
/// to a later function.
fn documented_fn(model: &PackedFile, source: &str, comment_end: usize) -> Option<u32> {
    let item = next_item_byte(source, comment_end)?;
    let item_at = u32::try_from(item).ok()?;
    let mut best: Option<(u32, u32)> = None;
    for (index, symbol) in model.symbols.iter().enumerate() {
        if symbol.kind != KIND_FN || item_at < symbol.span_start || item_at >= symbol.span_end {
            continue;
        }
        let start = usize::try_from(symbol.span_start).unwrap_or(0);
        if next_item_byte(source, start) != Some(item) {
            continue;
        }
        let len = symbol.span_end.saturating_sub(symbol.span_start);
        let Ok(id) = u32::try_from(index) else {
            continue;
        };
        if best.is_none_or(|(prev, _)| len < prev) {
            best = Some((len, id));
        }
    }
    best.map(|(_, id)| id)
}

fn tightest_fn(model: &PackedFile, byte: u32) -> Option<u32> {
    let mut best: Option<(u32, u32)> = None;
    for (index, symbol) in model.symbols.iter().enumerate() {
        if symbol.kind != KIND_FN || symbol.span_start > byte || byte >= symbol.span_end {
            continue;
        }
        let len = symbol.span_end.saturating_sub(symbol.span_start);
        let Ok(id) = u32::try_from(index) else {
            continue;
        };
        if best.is_none_or(|(prev, _)| len < prev) {
            best = Some((len, id));
        }
    }
    best.map(|(_, id)| id)
}

/// First byte of the item after `from`, skipping outer-doc trivia.
fn next_item_byte(source: &str, mut index: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    loop {
        while index < bytes.len() && is_ascii_ws(bytes[index]) {
            index += 1;
        }
        if index >= bytes.len() {
            return None;
        }
        if let Some((kind, end)) = comment_at(bytes, index) {
            if kind == CommentKind::Inner {
                return Some(index);
            }
            index = advance(index, end);
            continue;
        }
        if let Some(end) = attribute_end(source, index) {
            index = advance(index, end);
            continue;
        }
        return Some(index);
    }
}

fn attribute_end(source: &str, index: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    if bytes.get(index) != Some(&b'#') {
        return None;
    }
    let mut cursor = index + 1;
    while cursor < bytes.len() && is_ascii_ws(bytes[cursor]) {
        cursor += 1;
    }
    if bytes.get(cursor) == Some(&b'!') {
        return None;
    }
    if bytes.get(cursor) != Some(&b'[') {
        return None;
    }
    skip_brackets(source, cursor)
}

fn skip_brackets(source: &str, open: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut index = open + 1;
    let mut depth = 1u32;
    while index < bytes.len() {
        if let Some(end) = string_end(source, index) {
            index = advance(index, end);
            continue;
        }
        if let Some((_, end)) = comment_at(bytes, index) {
            index = advance(index, end);
            continue;
        }
        match bytes[index] {
            b'[' => {
                depth = depth.saturating_add(1);
                index += 1;
            }
            b']' => {
                depth = depth.saturating_sub(1);
                index += 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => index += 1,
        }
    }
    None
}

fn is_ascii_ws(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

fn comment_at(bytes: &[u8], index: usize) -> Option<(CommentKind, usize)> {
    if bytes.get(index) != Some(&b'/') {
        return None;
    }
    match bytes.get(index + 1) {
        Some(&b'/') => {
            let mut end = index + 2;
            while end < bytes.len() && bytes[end] != b'\n' {
                end += 1;
            }
            Some((line_doc_kind(bytes, index), end))
        }
        Some(&b'*') => Some((block_doc_kind(bytes, index), skip_block(bytes, index))),
        _ => None,
    }
}

fn line_doc_kind(bytes: &[u8], index: usize) -> CommentKind {
    match (bytes.get(index + 2), bytes.get(index + 3)) {
        (Some(b'/'), Some(b'/')) => CommentKind::Plain,
        (Some(b'/'), _) => CommentKind::Outer,
        (Some(b'!'), _) => CommentKind::Inner,
        _ => CommentKind::Plain,
    }
}

fn block_doc_kind(bytes: &[u8], index: usize) -> CommentKind {
    match (bytes.get(index + 2), bytes.get(index + 3)) {
        (Some(b'*'), Some(b'/' | b'*')) => CommentKind::Plain,
        (Some(b'*'), _) => CommentKind::Outer,
        (Some(b'!'), _) => CommentKind::Inner,
        _ => CommentKind::Plain,
    }
}

fn skip_block(bytes: &[u8], index: usize) -> usize {
    let mut cursor = index + 2;
    let mut depth = 1u32;
    while cursor + 1 < bytes.len() {
        if bytes[cursor] == b'/' && bytes[cursor + 1] == b'*' {
            depth = depth.saturating_add(1);
            cursor += 2;
            continue;
        }
        if bytes[cursor] == b'*' && bytes[cursor + 1] == b'/' {
            depth = depth.saturating_sub(1);
            cursor += 2;
            if depth == 0 {
                return cursor;
            }
            continue;
        }
        cursor += 1;
    }
    bytes.len()
}

fn string_end(source: &str, index: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    if !prev_ident(source, index)
        && let Some(end) = prefixed_string(bytes, index)
    {
        return Some(end);
    }
    match bytes.get(index) {
        Some(b'"') => Some(cooked_string(bytes, index)),
        Some(b'\'') => char_literal(bytes, index),
        _ => None,
    }
}

fn prev_ident(source: &str, index: usize) -> bool {
    // The scan steps one byte at a time, so `index` can land inside a multibyte
    // character such as '…'. Slicing to that byte panics.
    if index == 0 || index > source.len() || !source.is_char_boundary(index) {
        return false;
    }
    let mut prev = index - 1;
    while prev > 0 && !source.is_char_boundary(prev) {
        prev -= 1;
    }
    source[prev..index]
        .chars()
        .next()
        .is_some_and(|ch| ch == '_' || ch.is_alphanumeric())
}

fn prefixed_string(bytes: &[u8], index: usize) -> Option<usize> {
    match bytes.get(index).copied() {
        Some(b'r') => raw_string(bytes, index),
        Some(b'b') => byte_prefix(bytes, index),
        Some(b'c') => c_string(bytes, index),
        _ => None,
    }
}

fn byte_prefix(bytes: &[u8], index: usize) -> Option<usize> {
    match bytes.get(index + 1).copied() {
        Some(b'\'') => char_literal(bytes, index + 1),
        Some(b'"') => Some(cooked_string(bytes, index + 1)),
        Some(b'r') => raw_string(bytes, index + 1),
        _ => None,
    }
}

fn c_string(bytes: &[u8], index: usize) -> Option<usize> {
    match bytes.get(index + 1).copied() {
        Some(b'"') => Some(cooked_string(bytes, index + 1)),
        Some(b'r') => raw_string(bytes, index + 1),
        _ => None,
    }
}

fn raw_string(bytes: &[u8], index: usize) -> Option<usize> {
    if bytes.get(index) != Some(&b'r') {
        return None;
    }
    let mut cursor = index + 1;
    let mut hashes = 0usize;
    while bytes.get(cursor) == Some(&b'#') {
        hashes += 1;
        cursor += 1;
    }
    if bytes.get(cursor) != Some(&b'"') {
        return None;
    }
    cursor += 1;
    while cursor < bytes.len() {
        if bytes[cursor] == b'"' && hash_run(bytes, cursor + 1, hashes) {
            return Some(cursor + 1 + hashes);
        }
        cursor += 1;
    }
    Some(bytes.len())
}

fn hash_run(bytes: &[u8], index: usize, hashes: usize) -> bool {
    (0..hashes).all(|offset| bytes.get(index + offset) == Some(&b'#'))
}

fn cooked_string(bytes: &[u8], index: usize) -> usize {
    let mut cursor = index + 1;
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'\\' => {
                cursor += 1;
                if cursor < bytes.len() {
                    cursor += 1;
                }
            }
            b'"' => return cursor + 1,
            b'\n' => return cursor,
            _ => cursor += 1,
        }
    }
    bytes.len()
}

fn char_literal(bytes: &[u8], index: usize) -> Option<usize> {
    if bytes.get(index) != Some(&b'\'') {
        return None;
    }
    let next = *bytes.get(index + 1)?;
    if next == b'\\' {
        let mut cursor = index + 2;
        if bytes.get(cursor) == Some(&b'u') && bytes.get(cursor + 1) == Some(&b'{') {
            cursor += 2;
            while cursor < bytes.len() && bytes[cursor] != b'}' {
                cursor += 1;
            }
            if cursor < bytes.len() {
                cursor += 1;
            }
        } else if cursor < bytes.len() {
            cursor += 1;
        }
        return (bytes.get(cursor) == Some(&b'\'')).then_some(cursor + 1);
    }
    // One character, then the closing quote. '…' is three bytes, not one.
    if next == b'\'' {
        return None;
    }
    let close = index.checked_add(1)?.checked_add(utf8_char_width(next))?;
    (bytes.get(close) == Some(&b'\'')).then_some(close + 1)
}

fn utf8_char_width(first: u8) -> usize {
    match first {
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::SourceAt;
    use super::source_at;

    fn every_byte(source: &str) {
        for byte in 0..=source.len() {
            let _ = source_at(source, u32::try_from(byte).unwrap_or(u32::MAX));
        }
    }

    #[test]
    fn a_multibyte_character_is_not_split_while_scanning() {
        let char_lit = "overflow_character: Some('…');\nlet name = 1;\n";
        every_byte(char_lit);
        let mid = char_lit.find('…').unwrap() + 1;
        assert!(!char_lit.is_char_boundary(mid));
        assert!(matches!(
            source_at(char_lit, u32::try_from(mid).unwrap()),
            SourceAt::String
        ));
        let name = char_lit.find("name").unwrap();
        assert!(matches!(
            source_at(char_lit, u32::try_from(name).unwrap()),
            SourceAt::Code
        ));

        let bare = "fn show() {\n    let _ = 1 … 2;\n    let label = \"kept\";\n}\n";
        every_byte(bare);
        let mid = bare.find('…').unwrap() + 1;
        assert!(matches!(
            source_at(bare, u32::try_from(mid).unwrap()),
            SourceAt::Code
        ));
        let kept = bare.find("kept").unwrap();
        assert!(matches!(
            source_at(bare, u32::try_from(kept).unwrap()),
            SourceAt::String
        ));

        let ascii = "let name = 'a';\nlet other = 1;\n";
        let inside = ascii.find("'a'").unwrap() + 1;
        assert!(matches!(
            source_at(ascii, u32::try_from(inside).unwrap()),
            SourceAt::String
        ));
        let other = ascii.find("other").unwrap();
        assert!(matches!(
            source_at(ascii, u32::try_from(other).unwrap()),
            SourceAt::Code
        ));

        let escaped = "let name = '\\u{2026}';\nlet other = 1;\n";
        every_byte(escaped);
        let digits = escaped.find("2026").unwrap();
        assert!(matches!(
            source_at(escaped, u32::try_from(digits).unwrap()),
            SourceAt::String
        ));
        let other = escaped.find("other").unwrap();
        assert!(matches!(
            source_at(escaped, u32::try_from(other).unwrap()),
            SourceAt::Code
        ));

        let raw = "let name = r\"…\";\n";
        every_byte(raw);
        let at_r = raw.find("r\"").unwrap();
        assert!(matches!(
            source_at(raw, u32::try_from(at_r).unwrap()),
            SourceAt::String
        ));

        let prefixed = "let name = prefix\"kept\";\n";
        every_byte(prefixed);
        let at_r = prefixed.find("prefix").unwrap() + 1;
        assert_eq!(&prefixed[at_r..=at_r], "r");
        assert!(matches!(
            source_at(prefixed, u32::try_from(at_r).unwrap()),
            SourceAt::Code
        ));
        let kept = prefixed.find("kept").unwrap();
        assert!(matches!(
            source_at(prefixed, u32::try_from(kept).unwrap()),
            SourceAt::String
        ));

        // The byte in the middle of Some('…') in this file is what crashed the app.
        let call_path = include_str!("../ui/call_path.rs");
        let at = call_path.find("Some('…')").unwrap();
        let mid = at + "Some('".len() + 1;
        assert!(!call_path.is_char_boundary(mid));
        assert!(matches!(
            source_at(call_path, u32::try_from(mid).unwrap()),
            SourceAt::String
        ));
    }
}
