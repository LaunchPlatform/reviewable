//! Tree-sitter highlight queries. The UI paints plain text first and applies
//! these spans when a background job finishes.

use std::path::Path;

use tree_sitter::Parser;
use tree_sitter::Query;
use tree_sitter::QueryCursor;
use tree_sitter::StreamingIterator;

use crate::symbols::MAX_FILE_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Keyword,
    Function,
    Type,
    String,
    Number,
    Constant,
    Comment,
    Property,
    Punct,
    Variable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenSpan {
    pub start: u32,
    pub end: u32,
    pub kind: TokenKind,
}

/// One entry per source line. Offsets are bytes within that line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Highlighted {
    pub lines: Vec<Vec<TokenSpan>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lang {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
}

struct RawSpan {
    start: usize,
    end: usize,
    kind: TokenKind,
    order: u32,
}

pub fn can_highlight(path: &str) -> bool {
    language_of(Path::new(path)).is_some()
}

/// `None` means the view should stay plain text: unknown language, a file past
/// the index size cap, or a query that did not compile.
pub fn highlight_source(path: &str, source: &str) -> Option<Highlighted> {
    if source.len() as u64 > MAX_FILE_BYTES || source.as_bytes().contains(&0) {
        return None;
    }
    let lang = language_of(Path::new(path))?;
    let mut parser = Parser::new();
    parser.set_language(&grammar(lang)).ok()?;
    let tree = parser.parse(source, None)?;
    let query_src = highlight_query(lang);
    let query = Query::new(&grammar(lang), query_src).ok()?;
    let mut cursor = QueryCursor::new();
    let mut captures = cursor.captures(&query, tree.root_node(), source.as_bytes());
    let mut raw = Vec::new();
    let mut order = 0u32;
    while let Some((query_match, capture_index)) = captures.next() {
        let Some(capture) = query_match.captures().get(*capture_index) else {
            continue;
        };
        let Some(name) = query.capture_names().get(capture.index as usize) else {
            continue;
        };
        let Some(kind) = token_kind(name) else {
            continue;
        };
        let start = capture.node.start_byte();
        let end = capture.node.end_byte();
        if start < end && end <= source.len() {
            raw.push(RawSpan {
                start,
                end,
                kind,
                order,
            });
            order = order.saturating_add(1);
        }
    }
    Some(paint_lines(source, &mut raw))
}

fn paint_lines(source: &str, raw: &mut [RawSpan]) -> Highlighted {
    raw.sort_by(|left, right| {
        left.start
            .cmp(&right.start)
            .then(right.end.cmp(&left.end))
            .then(left.order.cmp(&right.order))
    });
    let mut paint = vec![None; source.len()];
    let mut rank_at = vec![0u8; source.len()];
    for span in raw.iter() {
        let rank = kind_rank(span.kind);
        for index in span.start..span.end {
            if rank >= rank_at[index] {
                paint[index] = Some(span.kind);
                rank_at[index] = rank;
            }
        }
    }
    let mut lines = Vec::new();
    let mut line_start = 0usize;
    for (index, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            lines.push(coalesce(&paint, line_start, index));
            line_start = index + 1;
        }
    }
    if line_start < source.len() || source.is_empty() {
        lines.push(coalesce(&paint, line_start, source.len()));
    }
    Highlighted { lines }
}

fn coalesce(paint: &[Option<TokenKind>], start: usize, end: usize) -> Vec<TokenSpan> {
    let end = end.min(paint.len());
    let mut spans = Vec::new();
    let mut index = start;
    while index < end {
        let Some(kind) = paint[index] else {
            index += 1;
            continue;
        };
        let span_start = index;
        index += 1;
        while index < end && paint[index] == Some(kind) {
            index += 1;
        }
        let byte_start = u32::try_from(span_start - start).unwrap_or(u32::MAX);
        let byte_end = u32::try_from(index - start).unwrap_or(u32::MAX);
        if byte_end > byte_start {
            spans.push(TokenSpan {
                start: byte_start,
                end: byte_end,
                kind,
            });
        }
    }
    spans
}

fn kind_rank(kind: TokenKind) -> u8 {
    match kind {
        TokenKind::Comment => 1,
        TokenKind::Punct => 2,
        TokenKind::Variable => 3,
        TokenKind::Property => 4,
        TokenKind::Number | TokenKind::Constant => 5,
        TokenKind::String => 6,
        TokenKind::Keyword => 7,
        TokenKind::Type => 8,
        TokenKind::Function => 9,
    }
}

fn token_kind(name: &str) -> Option<TokenKind> {
    let head = name.split('.').next().unwrap_or(name);
    match head {
        "keyword" | "conditional" | "repeat" | "exception" | "include" | "boolean" => {
            Some(TokenKind::Keyword)
        }
        "function" | "method" => Some(TokenKind::Function),
        "type" | "namespace" | "module" => Some(TokenKind::Type),
        "string" | "character" => Some(TokenKind::String),
        "number" | "float" => Some(TokenKind::Number),
        "constant" | "constructor" => Some(TokenKind::Constant),
        "comment" => Some(TokenKind::Comment),
        "property" | "field" | "attribute" => Some(TokenKind::Property),
        "punctuation" | "operator" => Some(TokenKind::Punct),
        "variable" | "parameter" | "label" => Some(TokenKind::Variable),
        _ => None,
    }
}

fn language_of(path: &Path) -> Option<Lang> {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("rs") => Some(Lang::Rust),
        Some("py") => Some(Lang::Python),
        Some("js" | "mjs" | "cjs" | "jsx") => Some(Lang::JavaScript),
        Some("ts") => Some(Lang::TypeScript),
        Some("tsx") => Some(Lang::Tsx),
        _ => None,
    }
}

fn grammar(lang: Lang) -> tree_sitter::Language {
    match lang {
        Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
        Lang::Python => tree_sitter_python::LANGUAGE.into(),
        Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
    }
}

fn highlight_query(lang: Lang) -> &'static str {
    match lang {
        Lang::Rust => tree_sitter_rust::HIGHLIGHTS_QUERY,
        Lang::Python => tree_sitter_python::HIGHLIGHTS_QUERY,
        Lang::JavaScript => tree_sitter_javascript::HIGHLIGHT_QUERY,
        Lang::TypeScript | Lang::Tsx => tree_sitter_typescript::HIGHLIGHTS_QUERY,
    }
}

#[cfg(test)]
mod tests {
    use super::TokenKind;
    use super::can_highlight;
    use super::highlight_source;

    fn slice(line: &str, start: u32, end: u32) -> &str {
        let end = (end as usize).min(line.len());
        let start = (start as usize).min(end);
        &line[start..end]
    }

    #[test]
    fn rust_keywords_and_functions_are_tagged() {
        let source = "fn greet(name: &str) -> String {\n    format!(\"hello\")\n}\n";
        let highlighted = highlight_source("src/lib.rs", source).expect("rust query");
        let first = source.lines().next().unwrap();
        let line = &highlighted.lines[0];
        assert!(line.iter().any(|span| {
            span.kind == TokenKind::Keyword && slice(first, span.start, span.end) == "fn"
        }));
        assert!(line.iter().any(|span| {
            span.kind == TokenKind::Function && slice(first, span.start, span.end) == "greet"
        }));
        let second = source.lines().nth(1).unwrap();
        assert!(highlighted.lines[1].iter().any(|span| {
            span.kind == TokenKind::String && slice(second, span.start, span.end).contains("hello")
        }));
    }

    #[test]
    fn python_def_is_a_keyword() {
        let source = "def greet():\n    return 1\n";
        let highlighted = highlight_source("app.py", source).expect("python query");
        let first = source.lines().next().unwrap();
        assert!(highlighted.lines[0].iter().any(|span| {
            span.kind == TokenKind::Keyword && slice(first, span.start, span.end) == "def"
        }));
        assert!(highlighted.lines[0].iter().any(|span| {
            span.kind == TokenKind::Function && slice(first, span.start, span.end) == "greet"
        }));
    }

    #[test]
    fn unknown_and_oversized_sources_stay_plain() {
        assert!(!can_highlight("notes.txt"));
        assert!(highlight_source("notes.txt", "fn greet() {}\n").is_none());
        let huge = "fn main() {}\n".repeat(40_000);
        assert!(huge.len() as u64 > crate::symbols::MAX_FILE_BYTES);
        assert!(highlight_source("huge.rs", &huge).is_none());
    }
}
