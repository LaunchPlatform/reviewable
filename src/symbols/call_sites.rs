//! Call expressions inside a function body, located on a line for the editor.
//!
//! Also parses the diagram node ids: a symbol address or the legacy
//! `path:line:name` label.

use reviewable_model::Address;
use reviewable_model::Focus;

use super::Symbol;
use super::SymbolIndex;
use super::call_targets_symbol;
use super::origin_is;
use super::same_symbol;

/// One call of `callee` inside a function body. The text is the call
/// (`self.show_cursor(`, `Type::show_cursor(`), not the callee's definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocatedCall {
    pub(crate) path: String,
    pub(crate) line: u32,
    pub(crate) start_col: usize,
    pub(crate) end_col: usize,
    pub(crate) text: String,
    pub(crate) callee: String,
    /// `reviewable://` reference address of this use.
    pub(crate) address: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CallSiteSpan {
    line: u32,
    start_col: usize,
    end_col: usize,
    text: String,
    byte_start: usize,
    byte_end: usize,
}

/// Calls of `callee` inside `symbol`, in source order.
pub(crate) fn call_sites_in(symbol: &Symbol, callee: &str) -> Vec<LocatedCall> {
    call_site_spans(&symbol.body, callee)
        .into_iter()
        .map(|span| LocatedCall {
            path: symbol.path.clone(),
            line: symbol.signature_end_line.saturating_add(span.line),
            start_col: span.start_col,
            end_col: span.end_col,
            text: span.text,
            callee: callee.to_owned(),
            address: reference_address(symbol, span.byte_start, span.byte_end),
        })
        .collect()
}

/// `from_id` is the caller and `to_id` is the callee.
///
/// Either id may be a `reviewable://` symbol address or the legacy
/// `path:line:name` label.
pub(crate) fn sites_for_edge(index: &SymbolIndex, from_id: &str, to_id: &str) -> Vec<LocatedCall> {
    let Some(caller) = caller_symbol(index, from_id) else {
        return Vec::new();
    };
    if let Some(target) = caller_symbol(index, to_id) {
        return sites_between(index, caller, target);
    }
    let Some(target_name) = node_symbol_name(to_id) else {
        return Vec::new();
    };
    call_sites_in(caller, target_name)
}

fn sites_between(index: &SymbolIndex, caller: &Symbol, target: &Symbol) -> Vec<LocatedCall> {
    let Some(source) = source_of(index, &caller.path) else {
        return Vec::new();
    };
    let mut sites = Vec::new();
    for call in &index.tree.calls {
        if !call_targets_symbol(&call.target, target) {
            continue;
        }
        let Some(path) = index.tree.paths.get(crate::idx(call.path_index)) else {
            continue;
        };
        if path != &caller.path || !origin_is(&call.origin, caller) {
            continue;
        }
        let Some(located) = located_call(source, caller, call.start, call.end, &target.name) else {
            continue;
        };
        if !sites.iter().any(|site: &LocatedCall| {
            site.line == located.line && site.start_col == located.start_col
        }) {
            sites.push(located);
        }
    }
    for call in index.extra_calls() {
        let Some(call_caller) = index.symbols.get(call.caller_index) else {
            continue;
        };
        let Some(call_target) = index.symbols.get(call.target_index) else {
            continue;
        };
        if !same_symbol(call_caller, caller) || !same_symbol(call_target, target) {
            continue;
        }
        let Some(located) = located_call(source, caller, call.start, call.end, &target.name) else {
            continue;
        };
        if !sites.iter().any(|site: &LocatedCall| {
            site.line == located.line && site.start_col == located.start_col
        }) {
            sites.push(located);
        }
    }
    sites.sort_by_key(|site| (site.line, site.start_col));
    sites
}

fn source_of<'a>(index: &'a SymbolIndex, path: &str) -> Option<&'a str> {
    let file_index = index.file_at.get(path).copied()?;
    Some(index.files.get(file_index)?.source.as_str())
}

fn located_call(
    source: &str,
    caller: &Symbol,
    name_start: u32,
    name_end: u32,
    target_name: &str,
) -> Option<LocatedCall> {
    let name_at = usize::try_from(name_start).ok()?;
    let name_stop = usize::try_from(name_end).ok()?;
    if name_at > source.len() || name_stop > source.len() {
        return None;
    }
    let bytes = source.as_bytes();
    let start = qualifier_start(bytes, name_at);
    let end = call_paren_end(bytes, name_stop);
    let span = span_on_callee_line(source, start, end, name_at)?;
    Some(LocatedCall {
        path: caller.path.clone(),
        line: span.line.saturating_add(1),
        start_col: span.start_col,
        end_col: span.end_col,
        text: span.text,
        callee: target_name.to_owned(),
        address: Address::worktree(&caller.path)
            .with_focus(Focus::Reference {
                start: u32::try_from(start).unwrap_or(name_start),
                end: u32::try_from(end).unwrap_or(name_end),
            })
            .to_string(),
    })
}

pub(super) fn caller_symbol<'a>(index: &'a SymbolIndex, id: &str) -> Option<&'a Symbol> {
    if let Some(symbol) = index
        .symbols
        .iter()
        .find(|symbol| symbol.address == id && symbol.is_function())
    {
        return Some(symbol);
    }
    let (path, line, _) = parse_node_id(id)?;
    index
        .symbols
        .iter()
        .find(|symbol| symbol.path == path && symbol.start_line == line && symbol.is_function())
}

/// Display name from a symbol address or a legacy `path:line:name` id.
pub(crate) fn node_symbol_name(id: &str) -> Option<&str> {
    if let Some(name) = address_symbol_name(id) {
        return Some(name);
    }
    parse_node_id(id).map(|(_, _, name)| name)
}

fn address_symbol_name(id: &str) -> Option<&str> {
    let fragment = id.split_once("#sym/")?.1;
    let last = fragment.rsplit_once('/').map_or(fragment, |(_, last)| last);
    let name = last.split_once(':')?.1;
    let name = name.split_once('@').map_or(name, |(name, _)| name);
    if name.is_empty() { None } else { Some(name) }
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
        byte_start: start,
        byte_end: end,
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
        .map_or(text.len(), |index| line_start + index)
}

fn reference_address(symbol: &Symbol, body_start_offset: usize, body_end_offset: usize) -> String {
    let start = symbol
        .body_start
        .saturating_add(u32::try_from(body_start_offset).unwrap_or(0));
    let end = symbol
        .body_start
        .saturating_add(u32::try_from(body_end_offset).unwrap_or(0));
    Address::worktree(&symbol.path)
        .with_focus(Focus::Reference { start, end })
        .to_string()
}

fn followed_by_call(bytes: &[u8], mut index: usize) -> bool {
    let mut spaces = 0;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() && spaces < 16 {
        index += 1;
        spaces += 1;
    }
    index < bytes.len() && bytes[index] == b'('
}

pub(super) fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

#[cfg(test)]
pub(super) fn mentions_call(body: &str, name: &str) -> bool {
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
