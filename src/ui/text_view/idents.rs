//! Identifier scanning on one line of source text. Pure functions.

use crate::highlight::TokenKind;
use crate::highlight::TokenSpan;

pub(in crate::ui) fn scan_idents(text: &str, tokens: &[TokenSpan]) -> Vec<(String, usize, usize)> {
    let mut found = scan_ident_slice(text, 0);
    if tokens.is_empty() {
        return found;
    }
    // Highlight queries do not tag every local. Skip strings and comments, then
    // keep any remaining name the index can resolve.
    found.retain(|(_, start, end)| !in_string_or_comment(text, tokens, *start, *end));
    found
}

pub(in crate::ui) fn in_string_or_comment(
    text: &str,
    tokens: &[TokenSpan],
    start: usize,
    end: usize,
) -> bool {
    let byte_start = char_to_byte(text, start);
    let byte_end = char_to_byte(text, end);
    tokens.iter().any(|token| {
        matches!(token.kind, TokenKind::String | TokenKind::Comment)
            && (token.start as usize) <= byte_start
            && byte_end <= token.end as usize
    })
}

pub(in crate::ui) fn char_to_byte(text: &str, char_index: usize) -> usize {
    text.chars().take(char_index).map(char::len_utf8).sum()
}

pub(super) fn column_byte(text: &str, char_index: usize) -> u32 {
    u32::try_from(char_to_byte(text, char_index)).unwrap_or(u32::MAX)
}

pub(super) fn ident_at_byte(text: &str, byte: u32) -> Option<(String, usize, usize)> {
    let byte = usize::try_from(byte).unwrap_or(usize::MAX);
    if byte > text.len() || !text.is_char_boundary(byte) {
        return None;
    }
    let char_index = text[..byte].chars().count();
    ident_range(text, char_index)
}

pub(in crate::ui) fn scan_ident_slice(text: &str, char_base: usize) -> Vec<(String, usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if !is_ident_char(chars[index]) || chars[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        while index < chars.len() && is_ident_char(chars[index]) {
            index += 1;
        }
        let name: String = chars[start..index].iter().collect();
        if !is_keyword(&name) {
            found.push((name, char_base + start, char_base + index));
        }
    }
    found
}

pub(in crate::ui) fn ident_at_cursor(
    text: &str,
    galley: &egui::Galley,
    local: egui::Vec2,
) -> Option<(String, usize, usize)> {
    let cursor = galley.cursor_from_pos(local);
    let mut index = cursor.index.0;
    let count = text.chars().count();
    if index >= count {
        index = count.saturating_sub(1);
    }
    if ident_at(text, index).is_none() && index > 0 {
        index -= 1;
    }
    let (name, start, end) = ident_range(text, index)?;
    Some((name, start, end))
}

/// Maximal run of Unicode letters, numbers, and `_` that contains `char_idx`.
/// Punctuation, including `.` and `(`, ends the run. This is not a syntax node.
pub(in crate::ui) fn word_span(text: &str, char_idx: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let char_idx = char_idx.min(chars.len() - 1);
    if !is_word_char(chars[char_idx]) {
        return None;
    }
    let mut start = char_idx;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = char_idx + 1;
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    Some((start, end))
}

pub(in crate::ui) fn is_word_char(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

pub(in crate::ui) fn ident_at(text: &str, char_idx: usize) -> Option<String> {
    ident_range(text, char_idx).map(|(name, _, _)| name)
}

pub(in crate::ui) fn ident_range(text: &str, char_idx: usize) -> Option<(String, usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let char_idx = char_idx.min(chars.len() - 1);
    if !is_ident_char(chars[char_idx]) {
        return None;
    }
    let mut start = char_idx;
    let mut end = char_idx;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    while end + 1 < chars.len() && is_ident_char(chars[end + 1]) {
        end += 1;
    }
    if chars[start].is_ascii_digit() {
        return None;
    }
    let name: String = chars[start..=end].iter().collect();
    if is_keyword(&name) {
        None
    } else {
        Some((name, start, end + 1))
    }
}

pub(in crate::ui) fn is_ident_char(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphanumeric()
}

pub(in crate::ui) fn is_keyword(name: &str) -> bool {
    matches!(
        name,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "def"
            | "class"
            | "elif"
            | "lambda"
            | "None"
            | "True"
            | "False"
            | "pass"
            | "raise"
            | "yield"
            | "from"
            | "import"
            | "global"
            | "nonlocal"
            | "with"
            | "function"
            | "var"
            | "new"
            | "this"
            | "typeof"
            | "void"
            | "delete"
            | "switch"
            | "case"
            | "default"
            | "throw"
            | "try"
            | "catch"
            | "finally"
            | "export"
            | "extends"
            | "interface"
            | "null"
            | "undefined"
            | "of"
            | "and"
            | "or"
            | "not"
            | "is"
    )
}

pub(in crate::ui) fn name_span(text: &str, name: &str) -> Option<(usize, usize)> {
    if name.is_empty() {
        return None;
    }
    scan_ident_slice(text, 0)
        .into_iter()
        .find(|(found, _, _)| found == name)
        .map(|(_, start, end)| (start, end))
}
