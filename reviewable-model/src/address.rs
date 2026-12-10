//! `reviewable://` addresses for a file, a line, a range, a symbol, or a reference.
//!
//! The commit id is the full lowercase Git object id. A real address never
//! shortens it. Paths are percent-encoded as in RFC 3986, and `/` between
//! components stays `/`.

use std::fmt::Write;

use crate::model::NONE;
use crate::model::PackedFile;
use crate::model::encode_name;
use crate::model::idx;
use crate::model::kind_name;

/// One step in a symbol address chain (`<kind>:<name>@b<byte>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    /// Short lowercase kind tag (`fn`, `struct`, `var`, etc.).
    pub kind: String,
    /// Decoded symbol display name.
    pub name: String,
    /// Byte offset of the symbol's name token in the source file.
    pub byte: u32,
}

/// Target location inside a file addressed by [`Address`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Focus {
    /// The file as a whole with no fragment.
    File,
    /// A single 1-based source line (`#L<line>`).
    Line {
        /// 1-based line number.
        line: u32,
    },
    /// A half-open line/column span (`#L<start_line>C<start_col>-L<end_line>C<end_col>`).
    Range {
        /// 1-based inclusive start line.
        start_line: u32,
        /// 1-based inclusive start column.
        start_col: u32,
        /// 1-based exclusive end line.
        end_line: u32,
        /// 1-based exclusive end column.
        end_col: u32,
    },
    /// A nested symbol path (`#sym/<kind>:<name>@b<byte>/...`).
    Symbol {
        /// Outer-to-inner symbol segments.
        segments: Vec<Segment>,
    },
    /// A byte span of a reference (`#ref@b<start>-b<end>`).
    Reference {
        /// Inclusive start byte offset.
        start: u32,
        /// Exclusive end byte offset.
        end: u32,
    },
}

/// Parsed `reviewable://` address pointing into a commit or the local worktree.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    /// An immutable file location at a full lowercase Git commit object id.
    Commit {
        /// Full lowercase 40- or 64-character Git commit object id.
        oid: String,
        /// Repository-relative slash-separated path.
        path: String,
        /// Location focus within the file.
        focus: Focus,
    },
    /// A file location in the current working tree.
    Worktree {
        /// Repository-relative slash-separated path.
        path: String,
        /// Location focus within the file.
        focus: Focus,
    },
}

impl Address {
    /// Builds a worktree file address with [`Focus::File`].
    pub fn worktree(path: &str) -> Self {
        Self::Worktree {
            path: path.to_owned(),
            focus: Focus::File,
        }
    }

    /// Builds a commit file address with [`Focus::File`].
    pub fn commit(oid: &str, path: &str) -> Self {
        Self::Commit {
            oid: oid.to_owned(),
            path: path.to_owned(),
            focus: Focus::File,
        }
    }

    /// Replaces this address's focus fragment and returns the updated address.
    #[must_use]
    pub fn with_focus(mut self, focus: Focus) -> Self {
        match &mut self {
            Self::Commit { focus: slot, .. } | Self::Worktree { focus: slot, .. } => {
                *slot = focus;
            }
        }
        self
    }

    /// Returns the repository-relative path component of this address.
    pub fn path(&self) -> &str {
        match self {
            Self::Commit { path, .. } | Self::Worktree { path, .. } => path,
        }
    }

    /// Returns the focus fragment of this address.
    pub fn focus(&self) -> &Focus {
        match self {
            Self::Commit { focus, .. } | Self::Worktree { focus, .. } => focus,
        }
    }

    /// Returns the 1-based start line when focused on a line or range.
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

/// Parses a `reviewable://` address string, returning `None` if malformed.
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

/// Builds a [`Focus::Symbol`] chain for symbol `id` in `file`.
pub fn symbol_focus(file: &PackedFile, id: u32) -> Option<Focus> {
    let mut segments = Vec::new();
    let mut cur = id;
    for _ in 0..64 {
        if cur == NONE {
            break;
        }
        let Some(symbol) = file.symbols.get(idx(cur)) else {
            break;
        };
        let name = file
            .strings
            .get(idx(symbol.name))
            .map_or("_", String::as_str);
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

/// Formats the full `reviewable://` symbol address for symbol `id` under `base`.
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
            .get(idx(id))
            .is_none_or(|symbol| symbol.name_byte < last.byte)
    });
    let end = start
        + order[start..].partition_point(|&id| {
            file.symbols
                .get(idx(id))
                .is_some_and(|symbol| symbol.name_byte == last.byte)
        });
    order[start..end]
        .iter()
        .copied()
        .find(|&id| chain_matches(file, id, segments))
}

/// Formats a single-line `reviewable://` address for `path` and 1-based `line`.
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
        let Some(symbol) = file.symbols.get(idx(cur)) else {
            return false;
        };
        if kind_name(symbol.kind) != segment.kind || symbol.name_byte != segment.byte {
            return false;
        }
        let name = file
            .strings
            .get(idx(symbol.name))
            .map_or("_", String::as_str);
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

/// Returns whether `text` is a full lowercase 40- or 64-character Git object id.
pub fn is_oid(text: &str) -> bool {
    matches!(text.len(), 40 | 64)
        && text.bytes().all(|byte| byte.is_ascii_hexdigit())
        && text.bytes().all(|byte| !byte.is_ascii_uppercase())
}

/// Percent-encodes each path component of `path` while preserving `/` separators.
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
            out.push(char::from(byte));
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
