//! Tree-sitter highlight queries. The UI paints plain text first and applies
//! these spans when a background job finishes.

mod blob;
mod revision;
mod viewport;
pub(crate) use blob::Blob;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::OnceLock;
pub(crate) use viewport::{Publisher, Viewport};

use tree_sitter::Node;
use tree_sitter::Parser;
use tree_sitter::Query;
use tree_sitter::QueryCursor;
use tree_sitter::Range;
use tree_sitter::StreamingIterator;

use reviewable_model::MAX_FILE_BYTES;

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TokenSpan {
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) kind: TokenKind,
}

/// One entry per source line. Offsets are bytes within that line.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Highlighted {
    /// Sparse source positions for remote patches. Full files use contiguous lines.
    pub(crate) source_lines: Option<Vec<u32>>,
    pub(crate) lines: Vec<Vec<TokenSpan>>,
}

struct RawSpan {
    start: usize,
    end: usize,
    kind: TokenKind,
    order: u32,
}

pub(crate) fn can_highlight(path: &str) -> bool {
    reviewable_model::for_highlight(Path::new(path)).is_some()
}

// A grammar's queries are immutable and independent of the repository.
// Only built-in languages reach this cache, so the registry bounds its size.
fn highlight_queries(lang: &dyn reviewable_model::Language) -> Arc<[Query]> {
    type Queries = HashMap<&'static str, Arc<OnceLock<Arc<[Query]>>>>;
    static CACHE: LazyLock<Mutex<Queries>> = LazyLock::new(Mutex::default);
    let slot = Arc::clone(
        CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(lang.id())
            .or_default(),
    );
    // Never hold an initialization gate while a speculative job compiles.
    if let Some(queries) = slot.get() {
        return Arc::clone(queries);
    }
    let queries = {
        let grammar = lang.grammar();
        lang.highlight_query()
            .into_iter()
            .chain(lang.extra_highlight_queries().iter().copied())
            .filter_map(|source| Query::new(&grammar, source).ok())
            .collect()
    };
    Arc::clone(slot.get_or_init(|| queries))
}

/// `None` means the view should stay plain text: unknown language, a file past
/// the index size cap, or no highlight query that compiled.
pub(crate) fn highlight_source(path: &str, source: &str) -> Option<Highlighted> {
    highlight_indexed(path, source, None, &mut || true)
}

/// Compile once on the index coordinator before workers race for a cold slot.
/// Foreground requests remain free to compile independently.
pub(crate) fn prepare_queries(path: &str) {
    if let Some(lang) = reviewable_model::for_highlight(Path::new(path)) {
        highlight_queries(lang);
    }
}

/// A supplied tree must be parsed from these bytes with the file's grammar.
pub(crate) fn highlight_indexed(
    path: &str,
    source: &str,
    tree: Option<&tree_sitter::Tree>,
    progress: &mut dyn FnMut() -> bool,
) -> Option<Highlighted> {
    if u64::try_from(source.len()).map_or(true, |len| len > MAX_FILE_BYTES)
        || source.as_bytes().contains(&0)
    {
        return None;
    }
    let lang = reviewable_model::for_highlight(Path::new(path))?;
    if let Some(tree) = tree {
        return highlight_with(lang, source, tree, progress);
    }

    let grammar = lang.grammar();
    let mut parser = Parser::new();
    parser.set_language(&grammar).ok()?;
    let tree = parser.parse(source, None)?;
    highlight_with(lang, source, &tree, progress)
}
#[cfg(test)]
fn highlight_tree(
    lang: &dyn reviewable_model::Language,
    source: &str,
    tree: &tree_sitter::Tree,
) -> Option<Highlighted> {
    highlight_with(lang, source, tree, &mut || true)
}

fn highlight_with(
    lang: &dyn reviewable_model::Language,
    source: &str,
    tree: &tree_sitter::Tree,
    progress: &mut dyn FnMut() -> bool,
) -> Option<Highlighted> {
    let queries = highlight_queries(lang);
    let mut raw = Vec::new();
    let mut order = 0u32;
    for query in queries.iter() {
        collect_captures(
            query,
            tree.root_node(),
            source,
            &Region::All,
            &mut raw,
            &mut order,
            progress,
        )?;
    }
    if !apply_inline(lang, tree.root_node(), source, &mut raw, &mut order) && queries.is_empty() {
        return None;
    }
    Some(paint_lines(source, &mut raw, 0))
}

/// Reparse named ranges with a second grammar and merge its captures.
///
/// Markdown's block grammar marks headings and fences. Emphasis, code spans,
/// and links live in the inline grammar, on the `inline` and table-cell ranges.
fn apply_inline(
    lang: &dyn reviewable_model::Language,
    root: Node<'_>,
    source: &str,
    raw: &mut Vec<RawSpan>,
    order: &mut u32,
) -> bool {
    let Some(inline) = lang.inline_highlight() else {
        return false;
    };
    // One included-range parse would lex every paragraph as a single inline
    // document, so an unclosed backtick in one paragraph swallows the next.
    let pieces = inline_pieces(root, inline.content_kinds);
    if pieces.is_empty() {
        return false;
    }
    let mut parser = Parser::new();
    if parser.set_language(&inline.grammar).is_err() {
        return false;
    }
    let Ok(query) = Query::new(&inline.grammar, inline.query) else {
        return false;
    };
    let mut parsed = false;
    for ranges in &pieces {
        if parser.set_included_ranges(ranges).is_err() {
            continue;
        }
        let Some(tree) = parser.parse(source, None) else {
            continue;
        };
        parsed = true;
        let _ = collect_captures(
            &query,
            tree.root_node(),
            source,
            &Region::Inline(ranges),
            raw,
            order,
            &mut || true,
        );
    }
    parsed
}

fn inline_pieces(root: Node<'_>, kinds: &[&str]) -> Vec<Vec<Range>> {
    let mut pieces = Vec::new();
    collect_inline_pieces(root, kinds, &mut pieces);
    pieces
}

fn collect_inline_pieces(node: Node<'_>, kinds: &[&str], out: &mut Vec<Vec<Range>>) {
    if kinds.contains(&node.kind()) {
        let mut ranges = Vec::new();
        push_inline_gaps(node, &mut ranges);
        if !ranges.is_empty() {
            out.push(ranges);
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_inline_pieces(child, kinds, out);
    }
}

/// The node's own bytes, minus named children such as a block-quote marker.
fn push_inline_gaps(node: Node<'_>, out: &mut Vec<Range>) {
    let mut cursor = node.walk();
    let named: Vec<Node<'_>> = node.children(&mut cursor).filter(Node::is_named).collect();
    if named.is_empty() {
        push_range(node.range(), out);
        return;
    }
    let mut start_byte = node.start_byte();
    let mut start_point = node.start_position();
    for child in &named {
        if child.start_byte() > start_byte {
            push_range(
                Range {
                    start_byte,
                    end_byte: child.start_byte(),
                    start_point,
                    end_point: child.start_position(),
                },
                out,
            );
        }
        start_byte = child.end_byte();
        start_point = child.end_position();
    }
    if node.end_byte() > start_byte {
        push_range(
            Range {
                start_byte,
                end_byte: node.end_byte(),
                start_point,
                end_point: node.end_position(),
            },
            out,
        );
    }
}

fn push_range(range: Range, out: &mut Vec<Range>) {
    if range.end_byte <= range.start_byte {
        return;
    }
    if out
        .last()
        .is_some_and(|prev| range.start_byte < prev.end_byte)
    {
        return;
    }
    out.push(range);
}

enum Region<'a> {
    All,
    Inline(&'a [Range]),
    Visible(std::ops::Range<usize>),
}

fn collect_captures(
    query: &Query,
    root: tree_sitter::Node<'_>,
    source: &str,
    clip: &Region<'_>,
    raw: &mut Vec<RawSpan>,
    order: &mut u32,
    progress: &mut dyn FnMut() -> bool,
) -> Option<()> {
    let mut cursor = QueryCursor::new();
    if let Region::Visible(range) = clip {
        cursor.set_byte_range(range.clone());
    }
    let mut count = 0usize;
    let mut captures = cursor.captures(query, root, source.as_bytes());
    while let Some((query_match, capture_index)) = captures.next() {
        if count.is_multiple_of(1024) && !progress() {
            return None;
        }
        count += 1;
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
        if start >= end || end > source.len() {
            continue;
        }
        // An inline node can exclude a block-quote marker that still sits
        // inside the capture's byte span. Keep only the bytes that were parsed.
        if let Region::Inline(ranges) = clip {
            for range in *ranges {
                let lo = start.max(range.start_byte);
                let hi = end.min(range.end_byte);
                if lo < hi {
                    push_raw(raw, order, lo, hi, kind);
                }
            }
        } else {
            push_raw(raw, order, start, end, kind);
        }
    }
    Some(())
}

fn push_raw(raw: &mut Vec<RawSpan>, order: &mut u32, start: usize, end: usize, kind: TokenKind) {
    raw.push(RawSpan {
        start,
        end,
        kind,
        order: *order,
    });
    *order = order.saturating_add(1);
}

fn paint_lines(source: &str, raw: &mut [RawSpan], offset: usize) -> Highlighted {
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
        // Clip after sorting so nested captures keep full-file precedence.
        for index in
            span.start.saturating_sub(offset)..span.end.saturating_sub(offset).min(source.len())
        {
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
    Highlighted {
        lines,
        source_lines: None,
    }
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
        TokenKind::Punct => 1,
        TokenKind::Variable => 2,
        TokenKind::Property => 3,
        TokenKind::Number | TokenKind::Constant => 4,
        TokenKind::String => 5,
        TokenKind::Keyword => 6,
        TokenKind::Type => 7,
        TokenKind::Function => 8,
        // A parent capture, such as a TOML pair, can cover a trailing comment.
        // Those bytes are the comment the reader sees, so the comment wins.
        TokenKind::Comment => 9,
    }
}

fn token_kind(name: &str) -> Option<TokenKind> {
    if let Some(kind) = markup_token(name) {
        return Some(kind);
    }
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

/// Captures whose first segment is not a code token, or a key capture that
/// must beat a plain `@string` on the same bytes.
fn markup_token(name: &str) -> Option<TokenKind> {
    if name.starts_with("string.special.key") {
        return Some(TokenKind::Type);
    }
    if name.starts_with("text.title") || name.starts_with("markup.heading") {
        return Some(TokenKind::Keyword);
    }
    if name.starts_with("text.literal") || name.starts_with("markup.raw") {
        return Some(TokenKind::String);
    }
    if name.starts_with("text.uri") || name.starts_with("markup.link") {
        return Some(TokenKind::Function);
    }
    if name.starts_with("text.reference") {
        return Some(TokenKind::Property);
    }
    if name.starts_with("text.strong")
        || name.starts_with("markup.strong")
        || name.starts_with("markup.bold")
    {
        return Some(TokenKind::Keyword);
    }
    if name.starts_with("text.emphasis") || name.starts_with("markup.italic") {
        return Some(TokenKind::Type);
    }
    None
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

    #[test]
    fn json_tags_keys_strings_numbers_and_comments() {
        let source = "{\n  \"name\": \"reviewable\",\n  \"ok\": true,\n  \"n\": 1\n}\n// note\n";
        let highlighted = highlight_source("settings.json", source).expect("json");
        let lines: Vec<&str> = source.lines().collect();
        assert_span(lines[1], &highlighted.lines[1], TokenKind::Type, "\"name\"");
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::String,
            "\"reviewable\"",
        );
        assert_span(lines[2], &highlighted.lines[2], TokenKind::Constant, "true");
        assert_span(lines[3], &highlighted.lines[3], TokenKind::Number, "1");
        assert_span(
            lines[5],
            &highlighted.lines[5],
            TokenKind::Comment,
            "// note",
        );
        assert!(can_highlight("tsconfig.jsonc"));
    }

    #[test]
    fn yaml_tags_keys_strings_numbers_and_comments() {
        let source = "name: reviewable # note\ncount: 1\nok: true\n";
        let highlighted = highlight_source("app.yaml", source).expect("yaml");
        let lines: Vec<&str> = source.lines().collect();
        assert_span(lines[0], &highlighted.lines[0], TokenKind::Type, "name");
        assert_span(
            lines[0],
            &highlighted.lines[0],
            TokenKind::String,
            "reviewable",
        );
        assert_span(
            lines[0],
            &highlighted.lines[0],
            TokenKind::Comment,
            "# note",
        );
        assert_span(lines[1], &highlighted.lines[1], TokenKind::Number, "1");
        assert_span(lines[2], &highlighted.lines[2], TokenKind::Keyword, "true");
        assert!(can_highlight("compose.yml"));
    }

    #[test]
    fn toml_tags_keys_strings_and_comments() {
        let source = "[package]\nname = \"reviewable\" # note\n";
        let highlighted = highlight_source("Cargo.toml", source).expect("toml");
        let lines: Vec<&str> = source.lines().collect();
        assert_span(lines[0], &highlighted.lines[0], TokenKind::Type, "package");
        assert_span(lines[1], &highlighted.lines[1], TokenKind::Type, "name");
        assert_span(lines[1], &highlighted.lines[1], TokenKind::Punct, "=");
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::String,
            "\"reviewable\"",
        );
        assert_span(
            lines[1],
            &highlighted.lines[1],
            TokenKind::Comment,
            "# note",
        );
        assert!(can_highlight("Cargo.lock"));
        assert!(can_highlight("Pipfile"));
    }

    #[test]
    fn markdown_tags_heading_emphasis_code_and_link() {
        let source = "# Title\n\nSee [docs](https://example.com) and `code`.\n\n**bold** *em*\n";
        let highlighted = highlight_source("README.md", source).expect("markdown");
        let lines: Vec<&str> = source.lines().collect();
        assert_span(lines[0], &highlighted.lines[0], TokenKind::Punct, "#");
        assert_span(lines[0], &highlighted.lines[0], TokenKind::Keyword, "Title");
        assert_span(lines[2], &highlighted.lines[2], TokenKind::Property, "docs");
        assert_span(
            lines[2],
            &highlighted.lines[2],
            TokenKind::Function,
            "https://example.com",
        );
        assert_span(lines[2], &highlighted.lines[2], TokenKind::String, "`code`");
        assert_span(
            lines[4],
            &highlighted.lines[4],
            TokenKind::Keyword,
            "**bold**",
        );
        assert_span(lines[4], &highlighted.lines[4], TokenKind::Type, "*em*");
        assert!(can_highlight("docs/guide.markdown"));
    }

    #[test]
    fn markdown_inline_spans_stay_inside_their_paragraph() {
        let source = "The character ` is special.\n\nClose it with `code`.\n";
        let highlighted = highlight_source("README.md", source).expect("markdown");
        assert!(
            highlighted.lines[1]
                .iter()
                .all(|span| span.kind != TokenKind::String),
            "blank line {:?}",
            highlighted.lines[1]
        );
        let lines: Vec<&str> = source.lines().collect();
        assert_span(lines[2], &highlighted.lines[2], TokenKind::String, "`code`");

        let quote = "> *hello\n> world*\n";
        let quoted = highlight_source("README.md", quote).expect("quote");
        let quote_lines: Vec<&str> = quote.lines().collect();
        for (line, spans) in quote_lines.iter().zip(&quoted.lines) {
            assert!(
                spans.iter().any(|span| {
                    span.kind == TokenKind::Punct
                        && slice(line, span.start, span.end).starts_with('>')
                }),
                "quote marker on {line:?}, spans={spans:?}"
            );
            assert!(
                spans
                    .iter()
                    .all(|span| span.start > 0 || span.kind == TokenKind::Punct),
                "marker stayed punctuation on {line:?}, spans={spans:?}"
            );
        }
    }

    #[test]
    fn html_void_elements_and_following_tags_are_colored() {
        let line = r#"<img src="mug.png"><h2>Travel mug</h2>"#;
        let highlighted = highlight_source("card.html", line).expect("html");
        let spans = &highlighted.lines[0];
        assert_span(line, spans, TokenKind::Type, "img");
        assert_span(line, spans, TokenKind::Property, "src");
        assert_span(line, spans, TokenKind::String, "mug.png");
        assert_span(line, spans, TokenKind::Type, "h2");
    }

    #[test]
    fn css_selectors_properties_and_values_are_colored() {
        let line = "article.card { color: #3685cf; opacity: 0.8; }";
        let highlighted = highlight_source("card.css", line).expect("css");
        let spans = &highlighted.lines[0];
        assert_span(line, spans, TokenKind::Type, "article");
        assert_span(line, spans, TokenKind::Property, "card");
        assert_span(line, spans, TokenKind::Property, "color");
        assert_span(line, spans, TokenKind::String, "#3685cf");
        assert_span(line, spans, TokenKind::Number, "0.8");
    }

    #[test]
    fn ini_xml_properties_hcl_and_dotenv_are_tagged() {
        let ini = "[server]\nport = 8080\n";
        let ini_hl = highlight_source(".editorconfig", ini).expect("ini");
        let ini_lines: Vec<&str> = ini.lines().collect();
        assert_span(ini_lines[0], &ini_hl.lines[0], TokenKind::Type, "server");
        assert_span(ini_lines[1], &ini_hl.lines[1], TokenKind::Property, "port");
        assert!(
            ini_hl.lines[1].iter().any(|span| {
                span.kind == TokenKind::String
                    && slice(ini_lines[1], span.start, span.end).contains("8080")
            }),
            "ini value {:?}",
            ini_hl.lines[1]
        );

        let xml = "<note id=\"1\">hello</note>\n";
        let xml_hl = highlight_source("pom.xml", xml).expect("xml");
        let xml_line = xml.lines().next().expect("line");
        assert_span(xml_line, &xml_hl.lines[0], TokenKind::Type, "note");
        assert_span(xml_line, &xml_hl.lines[0], TokenKind::Property, "id");
        assert_span(xml_line, &xml_hl.lines[0], TokenKind::String, "\"1\"");

        let props = "app.name=reviewable\n# note\n";
        let props_hl = highlight_source(".env", props).expect("properties");
        let props_lines: Vec<&str> = props.lines().collect();
        assert_span(
            props_lines[0],
            &props_hl.lines[0],
            TokenKind::Property,
            "app.name",
        );
        assert_span(
            props_lines[0],
            &props_hl.lines[0],
            TokenKind::String,
            "reviewable",
        );
        assert_span(
            props_lines[1],
            &props_hl.lines[1],
            TokenKind::Comment,
            "# note",
        );

        let hcl = "resource \"bucket\" \"main\" {\n  name = \"reviewable\" # note\n}\n";
        let hcl_hl = highlight_source("main.tf", hcl).expect("hcl");
        let hcl_lines: Vec<&str> = hcl.lines().collect();
        assert_span(hcl_lines[0], &hcl_hl.lines[0], TokenKind::Type, "resource");
        assert_span(
            hcl_lines[0],
            &hcl_hl.lines[0],
            TokenKind::String,
            "\"bucket\"",
        );
        assert_span(hcl_lines[1], &hcl_hl.lines[1], TokenKind::Property, "name");
        assert_span(hcl_lines[1], &hcl_hl.lines[1], TokenKind::Comment, "# note");
        assert!(can_highlight(".env.local"));
        assert!(can_highlight("app.cfg"));
        assert!(can_highlight("Info.plist"));
    }
}
