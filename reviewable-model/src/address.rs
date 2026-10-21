//! `reviewable://` addresses for a file, a line, a range, a symbol, or a reference.
//!
//! The commit id is the full lowercase Git object id. A real address never
//! shortens it. Paths are percent-encoded as in RFC 3986, and `/` between
//! components stays `/`.

use std::fmt::Write;

use crate::model::NONE;
use crate::model::PackedFile;
use crate::model::encode_name;
use crate::model::kind_name;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub kind: String,
    pub name: String,
    pub byte: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Focus {
    File,
    Line {
        line: u32,
    },
    Range {
        start_line: u32,
        start_col: u32,
        end_line: u32,
        end_col: u32,
    },
    Symbol {
        segments: Vec<Segment>,
    },
    Reference {
        start: u32,
        end: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    Commit {
        oid: String,
        path: String,
        focus: Focus,
    },
    Worktree {
        path: String,
        focus: Focus,
    },
}

impl Address {
    pub fn worktree(path: &str) -> Self {
        Self::Worktree {
            path: path.to_owned(),
            focus: Focus::File,
        }
    }

    pub fn commit(oid: &str, path: &str) -> Self {
        Self::Commit {
            oid: oid.to_owned(),
            path: path.to_owned(),
            focus: Focus::File,
        }
    }

    pub fn with_focus(mut self, focus: Focus) -> Self {
        match &mut self {
            Self::Commit { focus: slot, .. } | Self::Worktree { focus: slot, .. } => {
                *slot = focus;
            }
        }
        self
    }

    pub fn path(&self) -> &str {
        match self {
            Self::Commit { path, .. } | Self::Worktree { path, .. } => path,
        }
    }

    pub fn focus(&self) -> &Focus {
        match self {
            Self::Commit { focus, .. } | Self::Worktree { focus, .. } => focus,
        }
    }

    pub fn line(&self) -> Option<u32> {
        match self.focus() {
            Focus::Line { line } => Some(*line),
            Focus::Range { start_line, .. } => Some(*start_line),
            Focus::File | Focus::Symbol { .. } | Focus::Reference { .. } => None,
        }
    }
}

impl std::fmt::Display for Address {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Commit { oid, path, focus } => {
                write!(
                    formatter,
                    "reviewable://commit/{oid}/{}{}",
                    encode_path(path),
                    format_focus(focus)
                )
            }
            Self::Worktree { path, focus } => {
                write!(
                    formatter,
                    "reviewable://worktree/{}{}",
                    encode_path(path),
                    format_focus(focus)
                )
            }
        }
    }
}

pub fn parse(text: &str) -> Option<Address> {
    let rest = text.strip_prefix("reviewable://")?;
    let (head, fragment) = match rest.split_once('#') {
        Some((head, fragment)) => (head, Some(fragment)),
        None => (rest, None),
    };
    let focus = match fragment {
        None => Focus::File,
        Some(fragment) => parse_focus(fragment)?,
    };
    if let Some(path) = head.strip_prefix("worktree/") {
        let path = decode_path(path)?;
        return Some(Address::Worktree { path, focus });
    }
    let rest = head.strip_prefix("commit/")?;
    let (oid, path) = rest.split_once('/')?;
    if !is_oid(oid) {
        return None;
    }
    let path = decode_path(path)?;
    Some(Address::Commit {
        oid: oid.to_owned(),
        path,
        focus,
    })
}

pub fn symbol_focus(file: &PackedFile, id: u32) -> Option<Focus> {
    let mut segments = Vec::new();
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
        segments.push(Segment {
            kind: kind_name(symbol.kind).to_owned(),
            name: name.to_owned(),
            byte: symbol.name_byte,
        });
        cur = symbol.parent;
    }
    if segments.is_empty() || cur != NONE {
        return None;
    }
    segments.reverse();
    Some(Focus::Symbol { segments })
}

pub fn symbol_address(base: &Address, file: &PackedFile, id: u32) -> Option<String> {
    let focus = symbol_focus(file, id)?;
    Some(base.clone().with_focus(focus).to_string())
}

/// Binary-search the name-byte order and match the whole chain.
///
/// A URL with the right byte and the wrong parent does not resolve.
pub fn open_symbol(file: &PackedFile, segments: &[Segment]) -> Option<u32> {
    let last = segments.last()?;
    let order = &file.by_name_byte;
    let start = order.partition_point(|&id| {
        file.symbols
            .get(id as usize)
            .is_none_or(|symbol| symbol.name_byte < last.byte)
    });
    let end = start
        + order[start..].partition_point(|&id| {
            file.symbols
                .get(id as usize)
                .is_some_and(|symbol| symbol.name_byte == last.byte)
        });
    order[start..end]
        .iter()
        .copied()
        .find(|&id| chain_matches(file, id, segments))
}

pub fn line_address(commit: Option<&str>, path: &str, line: u32) -> String {
    let base = match commit {
        Some(oid) if is_oid(oid) => Address::commit(oid, path),
        _ => Address::worktree(path),
    };
    base.with_focus(Focus::Line { line }).to_string()
}

/// Whole-line range. A single line uses `#L<n>`. A span uses an exclusive end
/// at column 1 of the following line.
pub fn line_span_address(commit: Option<&str>, path: &str, start: u32, end: u32) -> String {
    let base = match commit {
        Some(oid) if is_oid(oid) => Address::commit(oid, path),
        _ => Address::worktree(path),
    };
    let focus = if start == 0 && end == 0 {
        Focus::File
    } else if start == end {
        Focus::Line { line: start }
    } else {
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        Focus::Range {
            start_line: start,
            start_col: 1,
            end_line: end.saturating_add(1),
            end_col: 1,
        }
    };
    base.with_focus(focus).to_string()
}

fn chain_matches(file: &PackedFile, id: u32, segments: &[Segment]) -> bool {
    let mut cur = id;
    for segment in segments.iter().rev() {
        let Some(symbol) = file.symbols.get(cur as usize) else {
            return false;
        };
        if kind_name(symbol.kind) != segment.kind || symbol.name_byte != segment.byte {
            return false;
        }
        let name = file
            .strings
            .get(symbol.name as usize)
            .map(String::as_str)
            .unwrap_or("_");
        if name != segment.name {
            return false;
        }
        cur = symbol.parent;
    }
    cur == NONE
}

fn format_focus(focus: &Focus) -> String {
    match focus {
        Focus::File => String::new(),
        Focus::Line { line } => format!("#L{line}"),
        Focus::Range {
            start_line,
            start_col,
            end_line,
            end_col,
        } => format!("#L{start_line}C{start_col}-L{end_line}C{end_col}"),
        Focus::Symbol { segments } => {
            let mut out = String::from("#sym");
            for segment in segments {
                out.push('/');
                out.push_str(segment.kind.as_str());
                out.push(':');
                out.push_str(&encode_name(&segment.name));
                let _ = write!(out, "@b{}", segment.byte);
            }
            out
        }
        Focus::Reference { start, end } => format!("#ref@b{start}-b{end}"),
    }
}

fn parse_focus(text: &str) -> Option<Focus> {
    if let Some(rest) = text.strip_prefix("L") {
        return parse_line_focus(rest);
    }
    if let Some(rest) = text.strip_prefix("sym/") {
        let mut segments = Vec::new();
        for part in rest.split('/') {
            segments.push(parse_segment(part)?);
        }
        if segments.is_empty() {
            return None;
        }
        return Some(Focus::Symbol { segments });
    }
    if let Some(rest) = text.strip_prefix("ref@b") {
        let (start, end) = rest.split_once("-b")?;
        let start = parse_u32(start)?;
        let end = parse_u32(end)?;
        if end < start {
            return None;
        }
        return Some(Focus::Reference { start, end });
    }
    None
}

fn parse_line_focus(text: &str) -> Option<Focus> {
    if let Some((start, end)) = text.split_once("-L") {
        let (start_line, start_col) = parse_line_col(start)?;
        let (end_line, end_col) = parse_line_col(end)?;
        return Some(Focus::Range {
            start_line,
            start_col,
            end_line,
            end_col,
        });
    }
    let line = parse_u32(text)?;
    Some(Focus::Line { line })
}

fn parse_line_col(text: &str) -> Option<(u32, u32)> {
    let (line, col) = text.split_once('C')?;
    Some((parse_u32(line)?, parse_u32(col)?))
}

fn parse_segment(text: &str) -> Option<Segment> {
    let (kind, rest) = text.split_once(':')?;
    let (name, byte) = rest.split_once("@b")?;
    if kind.is_empty() || !kind.bytes().all(|byte| byte.is_ascii_lowercase()) {
        return None;
    }
    Some(Segment {
        kind: kind.to_owned(),
        name: decode_component(name)?,
        byte: parse_u32(byte)?,
    })
}

fn parse_u32(text: &str) -> Option<u32> {
    if text.is_empty() || text.starts_with('0') && text != "0" {
        return None;
    }
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

pub fn is_oid(text: &str) -> bool {
    matches!(text.len(), 40 | 64)
        && text.bytes().all(|byte| byte.is_ascii_hexdigit())
        && text.bytes().all(|byte| !byte.is_ascii_uppercase())
}

pub fn encode_path(path: &str) -> String {
    let mut out = String::new();
    for (index, component) in path.split('/').enumerate() {
        if index > 0 {
            out.push('/');
        }
        out.push_str(&encode_component(component));
    }
    out
}

fn encode_component(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        let plain = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if plain {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn decode_path(text: &str) -> Option<String> {
    if text.starts_with('/') || text.contains("//") {
        return None;
    }
    let mut parts = Vec::new();
    for component in text.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return None;
        }
        parts.push(decode_component(component)?);
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

fn decode_component(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok()?;
            let value = u8::from_str_radix(hex, 16).ok()?;
            out.push(value);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::Address;
    use super::Focus;
    use super::line_span_address;
    use super::parse;

    #[test]
    fn path_encoding_and_line_ranges_round_trip() {
        let oid = "0123456789abcdef0123456789abcdef01234567";
        let address = Address::commit(oid, "src/my file.rs").with_focus(Focus::Range {
            start_line: 2,
            start_col: 9,
            end_line: 2,
            end_col: 13,
        });
        let text = address.to_string();
        assert_eq!(
            text,
            format!("reviewable://commit/{oid}/src/my%20file.rs#L2C9-L2C13")
        );
        assert_eq!(parse(&text), Some(address));
        assert!(parse("reviewable://commit/ABC/src/a.rs").is_none());
        assert!(parse("reviewable://worktree/../secret.rs").is_none());
        assert!(parse("reviewable://commit/abc/src/a.rs#L01").is_none());
        let note = line_span_address(None, "src/ui.rs", 10, 14);
        assert_eq!(note, "reviewable://worktree/src/ui.rs#L10C1-L15C1");
        assert_eq!(
            line_span_address(Some(oid), "src/ui.rs", 4, 4),
            format!("reviewable://commit/{oid}/src/ui.rs#L4")
        );
    }
}
