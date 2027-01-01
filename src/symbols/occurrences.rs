//! Occurrences of one resolved symbol inside the file that is open.
//!
//! Marks combine the definition with the same resolved sites used by References.
//! Hovering an identifier in a doc comment can select a unique binding of the
//! documented function. Identical spellings alone never add marks.

use reviewable_model::KIND_FN;
use reviewable_model::KIND_VAR;
use reviewable_model::PackedFile;

use super::NameRole;
use super::SymbolIndex;
use super::packed::byte_for;
use super::packed::line_limit;
use super::packed::line_of_byte;
use super::packed::line_start;
use super::packed::string_id;

/// One name in the open file, in char columns on a 1-based line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SymbolMark {
    pub(crate) line: u32,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

impl SymbolIndex {
    /// Read a single indexed row without scanning or parsing the source.
    pub(crate) fn map_line(
        &self,
        path: &str,
        line: u32,
    ) -> Option<(&str, &[crate::highlight::TokenSpan])> {
        let file = self.files.get(*self.file_at.get(path)?)?;
        let row = crate::idx(line.checked_sub(1)?);
        file.model.newlines.get(row)?;
        let spans = self
            .highlights
            .get(path)
            .and_then(|highlight| highlight.lines.get(row))
            .map_or(&[][..], Vec::as_slice);
        Some((self.line_text(path, line)?, spans))
    }

    /// The overview draws one connection per resolved edge. The editor can
    /// still cycle through every occurrence via the normal edge event.
    pub(crate) fn map_call_line(&self, from: &str, to: &str) -> Option<u32> {
        let caller = self.function_index_by_address(from)?;
        let target = self.function_index_by_address(to)?;
        let &(start, _) = self.call_graph.edge_spans.get(&(caller, target))?.first()?;
        let path = &self.symbols.get(caller)?.path;
        let file = self.files.get(*self.file_at.get(path)?)?;
        Some(line_of_byte(&file.model, start))
    }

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
        self.marks_of(path, symbol_index)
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
        let Some(symbol_index) = self.symbol_index_by_address(address) else {
            return Vec::new();
        };
        self.marks_of(path, symbol_index)
    }

    fn marks_of(&self, path: &str, symbol_index: usize) -> Vec<SymbolMark> {
        let symbol = &self.symbols[symbol_index];
        if symbol.address.is_empty() {
            return Vec::new();
        }
        let Some(&file_index) = self.file_at.get(path) else {
            return Vec::new();
        };
        let file = &self.files[file_index];
        let mut marks = Vec::new();
        if symbol.path == path
            && let Some(mark) = self.definition_mark(&symbol.address)
        {
            marks.push(mark);
        }
        for id in self.reference_site_ids(symbol_index, file_index) {
            // A resolved alias has its own spelling and length at the use site.
            if let Some(site) = file.model.sites.get(id)
                && let Some(name) = file.model.strings.get(crate::idx(site.name))
                && let Some(mark) =
                    mark_on_line(&file.source, &file.model, site.start, site.end, name)
            {
                marks.push(mark);
            }
        }
        marks.sort_by_key(|mark| (mark.line, mark.start, mark.end));
        marks.dedup();
        marks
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
        if !super::packed::identifier_at(&file.model, byte) {
            return self.doc_binding(file_index, byte, name);
        }
        match defined_at(&file.model, byte, name) {
            // An inherent impl header is a use of the type. Follow the
            // same links and scoped lookup as Go to definition.
            Defined::One(id)
                if file.grammar == "rust"
                    && file.model.symbols[crate::idx(id)].kind
                        == reviewable_model::model::KIND_IMPL => {}
            Defined::One(id) => {
                return self.symbol_position(u32::try_from(file_index).ok()?, id);
            }
            Defined::Many => return None,
            Defined::None => {}
        }
        let resolved = self.resolve_at_byte(name, path, line, byte_col)?;
        if !resolved.unique {
            return None;
        }
        // A precise link can distinguish repeated fields in the same file.
        if self.role_at(path, line, byte_col) == NameRole::Field
            && repeated_field(&file.model, name)
            && !self
                .type_site_at(file_index, byte, name)
                .is_some_and(|site| site.constrained)
            && self
                .linked_symbol(path, Some(line), Some(byte_col))
                .is_none()
        {
            return None;
        }
        self.symbol_index_by_address(&resolved.best.address)
    }

    /// The one parameter or other binding of the function this doc comment documents.
    pub(super) fn doc_binding(&self, file_index: usize, byte: u32, name: &str) -> Option<usize> {
        let file = self.files.get(file_index)?;
        let docs = &file.model.function_docs;
        let past = docs.partition_point(|&(start, _, _)| start <= byte);
        let &(_, end, function) = docs.get(past.checked_sub(1)?)?;
        if byte >= end {
            return None;
        }
        let fn_id = u32::try_from(
            file.model
                .symbols
                .iter()
                .position(|sym| sym.kind == KIND_FN && sym.span_start == function)?,
        )
        .ok()?;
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
