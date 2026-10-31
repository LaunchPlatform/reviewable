//! Occurrences of one resolved symbol inside the file that is open.
//!
//! A mark is a name the index already tied to that symbol: the definition's
//! name span, a reference whose target is that symbol, or a cross-file call
//! the tree resolved to it. An unresolved name is left alone. Identical
//! spellings are not a search.

use reviewable_model::PackedFile;

use super::NameRole;
use super::Symbol;
use super::SymbolIndex;
use super::call_targets_symbol;
use super::packed::byte_for;
use super::packed::line_limit;
use super::packed::line_of_byte;
use super::packed::line_start;
use super::packed::string_id;

/// One name in the open file, in char columns on a 1-based line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SymbolMark {
    pub line: u32,
    pub start: usize,
    pub end: usize,
}

impl SymbolIndex {
    /// Source line `line` (1-based), without the trailing newline.
    pub fn line_text(&self, path: &str, line: u32) -> Option<&str> {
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

    /// Names in `path` that are the same symbol as the name at `byte_col`.
    ///
    /// `byte_col` is the byte offset of the name on that line. Empty when the
    /// name does not resolve to one symbol.
    pub fn occurrence_marks(
        &self,
        path: &str,
        line: u32,
        byte_col: u32,
        name: &str,
    ) -> Vec<SymbolMark> {
        let Some(symbol_index) = self.hovered_symbol(path, line, byte_col, name) else {
            return Vec::new();
        };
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
            && origin_file as usize == file_index
            && let Some(range) = name_range(&file.model, packed_id)
        {
            ranges.push(range);
        }
        for site in &file.model.sites {
            if site.target == reviewable_model::NONE {
                continue;
            }
            let Some(hit) = self.symbol_in(file_index, site.target) else {
                continue;
            };
            if hit.address == symbol.address {
                ranges.push((site.start, site.end));
            }
        }
        self.cross_file_calls(path, symbol, &mut ranges);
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

    fn hovered_symbol(&self, path: &str, line: u32, byte_col: u32, name: &str) -> Option<usize> {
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
        let resolved = self.resolve_at_byte(name, path, line, byte_col)?;
        if !resolved.unique {
            return None;
        }
        if self.role_at(path, line, byte_col) == NameRole::Field && !sole_field(&file.model, name) {
            return None;
        }
        self.symbols
            .iter()
            .position(|item| item.address == resolved.best.address)
    }

    fn cross_file_calls(&self, path: &str, symbol: &Symbol, ranges: &mut Vec<(u32, u32)>) {
        for call in &self.tree.calls {
            let Some(call_path) = self.tree.paths.get(call.path_index as usize) else {
                continue;
            };
            if call_path != path || !call_targets_symbol(&call.target, symbol) {
                continue;
            }
            ranges.push((call.start, call.end));
        }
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

fn sole_field(file: &PackedFile, name: &str) -> bool {
    let Some(name_id) = string_id(file, name) else {
        return false;
    };
    file.symbols
        .iter()
        .filter(|symbol| symbol.name == name_id && symbol.kind == reviewable_model::KIND_FIELD)
        .count()
        == 1
}

fn name_range(file: &PackedFile, id: u32) -> Option<(u32, u32)> {
    let symbol = file.symbols.get(id as usize)?;
    let name = file.strings.get(symbol.name as usize)?;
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
