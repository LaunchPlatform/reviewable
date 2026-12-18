//! Tree-sitter highlight queries. The UI paints plain text first and applies
//! these spans when a background job finishes.

use std::path::Path;

use tree_sitter::Parser;
use tree_sitter::Query;
use tree_sitter::QueryCursor;
use tree_sitter::StreamingIterator;

use reviewable_model::MAX_FILE_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TokenKind {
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
pub(crate) struct TokenSpan {
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) kind: TokenKind,
}

/// One entry per source line. Offsets are bytes within that line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Highlighted {
    pub(crate) lines: Vec<Vec<TokenSpan>>,
}

struct RawSpan {
    start: usize,
    end: usize,
    kind: TokenKind,
    order: u32,
}

pub(crate) fn can_highlight(path: &str) -> bool {
    reviewable_model::for_path(Path::new(path)).is_some_and(|lang| {
        lang.highlight_query().is_some() || !lang.extra_highlight_queries().is_empty()
    })
}

/// `None` means the view should stay plain text: unknown language, a file past
/// the index size cap, or no highlight query that compiled.
pub(crate) fn highlight_source(path: &str, source: &str) -> Option<Highlighted> {
    if u64::try_from(source.len()).map_or(true, |len| len > MAX_FILE_BYTES)
        || source.as_bytes().contains(&0)
    {
        return None;
    }
    let lang = reviewable_model::for_path(Path::new(path))?;
    let mut queries = Vec::new();
    if let Some(query) = lang.highlight_query() {
        queries.push(query);
    }
    queries.extend(lang.extra_highlight_queries().iter().copied());
    if queries.is_empty() {
        return None;
    }
    let grammar = lang.grammar();
    let mut parser = Parser::new();
    parser.set_language(&grammar).ok()?;
    let tree = parser.parse(source, None)?;
    let mut raw = Vec::new();
    let mut order = 0u32;
    let mut compiled = false;
    for query_src in queries {
        let Ok(query) = Query::new(&grammar, query_src) else {
            continue;
        };
        compiled = true;
        collect_captures(&query, tree.root_node(), source, &mut raw, &mut order);
    }
    if !compiled {
        return None;
    }
    Some(paint_lines(source, &mut raw))
}

fn collect_captures(
    query: &Query,
    root: tree_sitter::Node<'_>,
    source: &str,
    raw: &mut Vec<RawSpan>,
    order: &mut u32,
) {
    let mut cursor = QueryCursor::new();
    let mut captures = cursor.captures(query, root, source.as_bytes());
    while let Some((query_match, capture_index)) = captures.next() {
        let Some(capture) = query_match.captures().get(*capture_index) else {
            continue;
        };
        let Some(name) = query.capture_names().get(crate::idx(capture.index)) else {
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
                order: *order,
            });
            *order = order.saturating_add(1);
        }
    }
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
        // `tag` is a JSX intrinsic element. Unmapped, it stays a generic variable.
        "type" | "namespace" | "module" | "tag" => Some(TokenKind::Type),
        "string" | "character" => Some(TokenKind::String),
        "number" | "float" => Some(TokenKind::Number),
        "constant" | "constructor" => Some(TokenKind::Constant),
        "comment" => Some(TokenKind::Comment),
        "property" | "field" | "attribute" => Some(TokenKind::Property),
        // C tags `.` and `;` as `@delimiter`. Unmapped, that punctuation stays plain.
        "punctuation" | "operator" | "delimiter" => Some(TokenKind::Punct),
        "variable" | "parameter" | "label" => Some(TokenKind::Variable),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use reviewable_model::MAX_FILE_BYTES;

    use super::TokenKind;
    use super::can_highlight;
    use super::highlight_source;

    fn slice(line: &str, start: u32, end: u32) -> &str {
        let end = crate::idx(end).min(line.len());
        let start = crate::idx(start).min(end);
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

    fn assert_span(line: &str, spans: &[super::TokenSpan], kind: TokenKind, text: &str) {
        assert!(
            spans
                .iter()
                .any(|span| span.kind == kind && slice(line, span.start, span.end) == text),
            "expected {kind:?} {text:?} on {line:?}, spans={spans:?}"
        );
    }

    #[test]
    fn typescript_tags_return_string_and_comment() {
        let source = "function greet(): string {\n    return \"hello\"; // note\n}\n";
        let highlighted = highlight_source("app.ts", source).expect("typescript query");
        let lines: Vec<&str> = source.lines().collect();
        assert_span(
            lines[0],
            &highlighted.lines[0],
            TokenKind::Keyword,
            "function",
        );
        assert_span(lines[0], &highlighted.lines[0], TokenKind::Type, "string");
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::Keyword,
            "return",
        );
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::String,
            "\"hello\"",
        );
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::Comment,
            "// note",
        );
    }

    #[test]
    fn swift_tags_func_name_string_and_comment() {
        let source = "func greet(name: String) -> String {\n    return \"hello\" // note\n}\n";
        let highlighted = highlight_source("App.swift", source).expect("swift query");
        let lines: Vec<&str> = source.lines().collect();
        assert_span(lines[0], &highlighted.lines[0], TokenKind::Keyword, "func");
        assert_span(
            lines[0],
            &highlighted.lines[0],
            TokenKind::Function,
            "greet",
        );
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::String,
            "\"hello\"",
        );
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::Comment,
            "// note",
        );
    }

    #[test]
    fn jsx_and_tsx_tag_intrinsic_elements() {
        let source = "const panel = <div>{\"hello\"}</div>; // note\n";
        for path in ["view.jsx", "view.tsx"] {
            let highlighted = highlight_source(path, source).expect(path);
            let line = source.lines().next().expect("line");
            let spans = &highlighted.lines[0];
            assert_span(line, spans, TokenKind::Keyword, "const");
            assert_span(line, spans, TokenKind::Type, "div");
            assert_span(line, spans, TokenKind::String, "\"hello\"");
            assert_span(line, spans, TokenKind::Comment, "// note");
        }
    }

    #[test]
    fn go_tags_keyword_string_and_comment() {
        let source = "func greet() string {\n    return \"hello\" // note\n}\n";
        let highlighted = highlight_source("greet.go", source).expect("go query");
        let lines: Vec<&str> = source.lines().collect();
        assert_span(lines[0], &highlighted.lines[0], TokenKind::Keyword, "func");
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::Keyword,
            "return",
        );
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::String,
            "\"hello\"",
        );
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::Comment,
            "// note",
        );
    }

    #[test]
    fn java_tags_keyword_string_and_comment() {
        let source = "class Greeter {\n    String greet() { return \"hello\"; } // note\n}\n";
        let highlighted = highlight_source("Greeter.java", source).expect("java query");
        let lines: Vec<&str> = source.lines().collect();
        assert_span(lines[0], &highlighted.lines[0], TokenKind::Keyword, "class");
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::Keyword,
            "return",
        );
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::String,
            "\"hello\"",
        );
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::Comment,
            "// note",
        );
    }

    #[test]
    fn c_tags_keyword_string_comment_and_delimiter() {
        let source = "const char *greet(void) {\n    return \"hello\"; /* note */\n}\n";
        let highlighted = highlight_source("greet.c", source).expect("c query");
        let lines: Vec<&str> = source.lines().collect();
        assert_span(lines[0], &highlighted.lines[0], TokenKind::Keyword, "const");
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::Keyword,
            "return",
        );
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::String,
            "\"hello\"",
        );
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::Comment,
            "/* note */",
        );
        assert_span(lines[1], &highlighted.lines[1], TokenKind::Punct, ";");
    }

    #[test]
    fn unknown_and_oversized_sources_stay_plain() {
        assert!(!can_highlight("notes.txt"));
        assert!(highlight_source("notes.txt", "fn greet() {}\n").is_none());
        let huge = "fn main() {}\n".repeat(40_000);
        assert!(u64::try_from(huge.len()).is_ok_and(|len| len > MAX_FILE_BYTES));
        assert!(highlight_source("huge.rs", &huge).is_none());
    }
}
