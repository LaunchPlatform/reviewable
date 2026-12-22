//! Decide whether the text before a `{` is a scope header.

use super::Family;

const LABEL_LIMIT: usize = 140;
pub(super) const MAX_SCOPE_LINE: usize = 8192;
const HEADER_WINDOW: usize = 240;
const HEADER_WALK: usize = 12;
const RUST_PARAMETER_WALK: usize = 64;
/// Bytes of header text the backward walk may copy. A data line of `{ ... },`
/// stops at this budget instead of re-joining every previous line.
const HEADER_BYTE_BUDGET: usize = 2_048;

const CONTROL: &[&str] = &[
    "if",
    "else",
    "elif",
    "for",
    "while",
    "do",
    "switch",
    "catch",
    "try",
    "finally",
    "with",
    "foreach",
    "lock",
    "synchronized",
    "unless",
    "when",
    "loop",
    "match",
];

const REJECT: &[&str] = &[
    "return", "throw", "new", "delete", "case", "yield", "await", "sizeof", "switch", "else",
    "elif",
];

const RUST_MODS: &[&str] = &["default", "async", "unsafe", "const", "extern"];
const RUST_KINDS: &[&str] = &["fn", "impl", "trait", "struct", "enum", "mod", "union"];

const JAVA_MODS: &[&str] = &[
    "public",
    "private",
    "protected",
    "internal",
    "static",
    "final",
    "abstract",
    "sealed",
    "partial",
    "readonly",
    "virtual",
    "override",
    "async",
    "open",
    "data",
    "inner",
    "file",
    "unsafe",
    "extern",
    "const",
    "export",
    "default",
    "synchronized",
    "native",
];

const SWIFT_MODS: &[&str] = &[
    "public",
    "private",
    "fileprivate",
    "internal",
    "open",
    "final",
    "override",
    "static",
    "mutating",
    "nonmutating",
    "async",
    "weak",
    "unowned",
    "convenience",
    "required",
    "indirect",
    "lazy",
    "optional",
    "dynamic",
    "infix",
    "prefix",
    "postfix",
];

const SWIFT_KINDS: &[&str] = &[
    "func",
    "init",
    "subscript",
    "class",
    "struct",
    "enum",
    "protocol",
    "extension",
    "actor",
    "typealias",
];

const JAVA_KINDS: &[&str] = &[
    "class",
    "interface",
    "enum",
    "struct",
    "record",
    "namespace",
    "object",
    "trait",
];

const GENERIC_MODS: &[&str] = &[
    "async",
    "unsafe",
    "static",
    "public",
    "private",
    "protected",
    "internal",
    "final",
    "abstract",
    "override",
    "virtual",
    "const",
    "open",
    "data",
];

const GENERIC_KINDS: &[&str] = &[
    "function",
    "func",
    "fn",
    "fun",
    "class",
    "struct",
    "enum",
    "interface",
    "impl",
    "trait",
    "namespace",
    "module",
    "defun",
    "defn",
    "type",
    "object",
    "record",
];

pub(super) struct HeaderParts {
    pub(super) start_line: u32,
    pub(super) text: String,
    pub(super) lead: String,
}

pub(super) fn is_scope_header(text: &str, family: Family) -> bool {
    let normalized = normalize_header(text);
    let header = normalized.trim_start_matches(['}', ' ', '\t']);
    let header = header.trim();
    if header.is_empty() || starts_control(header) || starts_reject(header) {
        return false;
    }
    if !parens_balanced(header, family) {
        return false;
    }
    match family {
        Family::Rust => is_rust_decl(header),
        Family::Go => is_go_decl(header),
        Family::Js => is_js_header(header),
        Family::C => is_c_header(header),
        Family::Java => is_java_header(header),
        Family::Swift => is_swift_header(header),
        Family::Python | Family::Generic => is_generic_header(header),
    }
}

pub(super) fn normalize_label(text: &str) -> String {
    // Truncate only for display. Classification needs the closing parentheses.
    truncate_label(&normalize_header(text))
}

fn normalize_header(text: &str) -> String {
    let mut label = String::new();
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            pending_space = !label.is_empty();
            continue;
        }
        if pending_space {
            label.push(' ');
            pending_space = false;
        }
        label.push(ch);
    }
    let label = label.trim().trim_end_matches('{').trim().to_owned();
    let label = label.trim_end_matches(',').trim().to_owned();
    let label = label.replace(" ,", ",");
    label.replace("( ", "(").replace(" )", ")")
}

pub(super) fn extract_header(
    lines: &[&str],
    line_index: usize,
    col: usize,
    family: Family,
) -> Option<HeaderParts> {
    let raw = lines.get(line_index)?;
    if raw.len() > MAX_SCOPE_LINE {
        return None;
    }
    let col = floor_boundary(raw, col.min(raw.len()));
    let window = floor_boundary(raw, col.saturating_sub(HEADER_WINDOW));
    let before = clean_header_fragment(&raw[window..col], family);
    if !before.is_empty() && is_control_header(&before) {
        return None;
    }
    let mut budget = HEADER_BYTE_BUDGET;
    let mut parts = Vec::new();
    let mut decl = line_index;
    if !before.is_empty() {
        if before.len() > budget {
            return None;
        }
        budget -= before.len();
        parts.push(before);
    }
    // `{` after `, ( [ = : ?` on this line is an expression, not a signature
    // that continues upward. A `{` that starts the line still walks, so a
    // `where` clause or a parameter list can sit on the lines above.
    if !same_line_blocks_walk(raw, col) {
        let mut cursor = line_index;
        let mut steps = 0usize;
        while cursor > 0 && budget > 0 {
            let so_far = parts.join(" ");
            if !so_far.is_empty() && is_scope_header(&so_far, family) {
                break;
            }
            let inside_header = !so_far.is_empty() && !parens_balanced(&so_far, family);
            // Rustfmt puts each parameter on its own line in long signatures.
            // Allow extra steps only while looking for the opening parenthesis.
            if steps >= HEADER_WALK
                && (family != Family::Rust || !inside_header || steps >= RUST_PARAMETER_WALK)
            {
                break;
            }
            cursor -= 1;
            let prev = lines.get(cursor)?;
            if prev.is_empty() || prev.len() > MAX_SCOPE_LINE || prev.len() > budget {
                break;
            }
            let trimmed = prev.trim();
            if trimmed.is_empty()
                || closes_previous_item(trimmed, family)
                || already_opened_scope(trimmed, family)
            {
                break;
            }
            if is_ignorable_header_line(trimmed) {
                continue;
            }
            let stripped = clean_header_fragment(trimmed, family);
            if stripped.is_empty() {
                continue;
            }
            if is_decorator_line(&stripped) {
                steps += 1;
                continue;
            }
            if !inside_header
                && (trimmed.starts_with('#') || is_finished_statement(&stripped, family))
            {
                break;
            }
            if stripped.len() > budget {
                break;
            }
            budget -= stripped.len();
            parts.insert(0, stripped);
            decl = cursor;
            steps += 1;
        }
    }
    if parts.is_empty() || parts.join(" ").trim().is_empty() {
        return None;
    }
    let lead = leading_whitespace(lines.get(decl).unwrap_or(&"")).to_owned();
    Some(HeaderParts {
        start_line: line_number(decl),
        text: parts.join(" "),
        lead,
    })
}

/// The non-whitespace character before `{` on this line opens an expression.
fn same_line_blocks_walk(line: &str, col: usize) -> bool {
    let end = col.min(line.len());
    let Some(token) = line[..end].chars().rev().find(|ch| !ch.is_whitespace()) else {
        return false;
    };
    matches!(token, ',' | '(' | '[' | '=' | ':' | '?')
}

/// A line that already ends in a brace opened or closed a scope. Walking through
/// it lets a later `{`, such as a struct literal, claim the signature above.
fn already_opened_scope(trimmed: &str, family: Family) -> bool {
    let code = strip_line_comment(trimmed, family);
    let code = code.trim_end();
    code.ends_with('{') || code.ends_with('}') || code.ends_with("};")
}

/// A bare `}` ends the previous item. Skipping it lets the walk swallow that item.
fn closes_previous_item(trimmed: &str, family: Family) -> bool {
    if matches!(trimmed, "}" | "};") {
        return true;
    }
    let code = strip_line_comment(trimmed, family);
    matches!(code.trim(), "}" | "};")
}

pub(super) fn leading_whitespace(line: &str) -> &str {
    let end = line
        .find(|ch: char| ch != ' ' && ch != '\t')
        .unwrap_or(line.len());
    &line[..end]
}

fn line_number(index: usize) -> u32 {
    u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX)
}

fn truncate_label(label: &str) -> String {
    if label.chars().count() <= LABEL_LIMIT {
        return label.to_owned();
    }
    let mut out: String = label.chars().take(LABEL_LIMIT - 1).collect();
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('…');
    out
}

fn floor_boundary(text: &str, mut index: usize) -> usize {
    if index > text.len() {
        return text.len();
    }
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn is_control_header(text: &str) -> bool {
    let header = normalize_header(text);
    starts_control(&header) || starts_reject(&header)
}

fn starts_control(text: &str) -> bool {
    starts_keyword(text, CONTROL)
}

fn starts_reject(text: &str) -> bool {
    starts_keyword(text, REJECT)
}

fn starts_keyword(text: &str, words: &[&str]) -> bool {
    let text = text.trim_start();
    words.iter().any(|word| consume_word(text, word).is_some())
}

fn consume_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let rest = text.strip_prefix(word)?;
    if rest.chars().next().is_some_and(is_word_char) {
        return None;
    }
    Some(rest)
}

fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_name_char(ch: char) -> bool {
    is_word_char(ch) || ch == '$' || ch == '#'
}

pub(super) fn parens_balanced(text: &str, family: Family) -> bool {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut index = 0usize;
    while index < bytes.len() {
        let ch = bytes[index];
        if !text.is_char_boundary(index) {
            index += 1;
            continue;
        }
        if let Some(open) = quote {
            if ch == b'\\' {
                index += 2;
                continue;
            }
            if ch == open {
                quote = None;
            }
            index += 1;
            continue;
        }
        if family == Family::Rust && ch == b'\'' {
            if bytes.get(index + 1) == Some(&b'\\') {
                index += 3;
                continue;
            }
            if bytes.get(index + 2) == Some(&b'\'') {
                index += 3;
                continue;
            }
            index += 1;
            continue;
        }
        if ch == b'"' || ch == b'`' || (ch == b'\'' && family != Family::Rust) {
            quote = Some(ch);
            index += 1;
            continue;
        }
        if ch == b'(' {
            depth += 1;
        } else if ch == b')' {
            depth -= 1;
            if depth < 0 {
                return false;
            }
        }
        index += 1;
    }
    if family == Family::Rust && quote.is_some() {
        return false;
    }
    depth == 0
}

fn strip_line_comment(text: &str, family: Family) -> String {
    let bytes = text.as_bytes();
    let mut quote: Option<u8> = None;
    let mut index = 0usize;
    while index < bytes.len() {
        if !text.is_char_boundary(index) {
            index += 1;
            continue;
        }
        let ch = bytes[index];
        if let Some(open) = quote {
            if ch == b'\\' {
                index += 2;
                continue;
            }
            if ch == open {
                quote = None;
            }
            index += 1;
            continue;
        }
        if family == Family::Rust && ch == b'\'' {
            if bytes.get(index + 1) == Some(&b'\\') {
                index += 3;
                continue;
            }
            if bytes.get(index + 2) == Some(&b'\'') {
                index += 3;
                continue;
            }
            index += 1;
            continue;
        }
        if ch == b'"' || ch == b'`' || (ch == b'\'' && family != Family::Rust) {
            quote = Some(ch);
            index += 1;
            continue;
        }
        if ch == b'/' && bytes.get(index + 1) == Some(&b'/') {
            return text[..index].to_owned();
        }
        index += 1;
    }
    text.to_owned()
}

fn clean_header_fragment(text: &str, family: Family) -> String {
    let stripped = strip_line_comment(text, family);
    let trimmed = stripped.trim();
    trimmed
        .trim_start_matches(|ch: char| ch == '}' || ch.is_whitespace())
        .trim()
        .to_owned()
}

fn is_decorator_line(text: &str) -> bool {
    let text = text.trim_start();
    if text.starts_with("#[") {
        return true;
    }
    let mut chars = text.chars();
    chars.next() == Some('@')
        && chars
            .next()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')
}

fn is_ignorable_header_line(trimmed: &str) -> bool {
    trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
        || trimmed.starts_with("*/")
}

fn is_continuation_line(stripped: &str) -> bool {
    let text = stripped.trim_end();
    if text.ends_with([',', '(', '\\', '[']) {
        return true;
    }
    starts_keyword(
        text,
        &["where", "extends", "implements", "throws", "requires"],
    )
}

fn is_finished_statement(text: &str, family: Family) -> bool {
    if text.is_empty() || is_decorator_line(text) || is_continuation_line(text) {
        return false;
    }
    if !parens_balanced(text, family) {
        return false;
    }
    let trimmed = text.trim_end();
    if trimmed.ends_with([';', '{', '}']) {
        return true;
    }
    if trimmed.ends_with(':') && !text.contains('(') {
        return true;
    }
    if is_shouty(trimmed) {
        return true;
    }
    text.contains('=') && !text.contains("=>")
}

fn is_shouty(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_uppercase() {
        return false;
    }
    let mut more = false;
    for ch in chars {
        more = true;
        if !(ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_') {
            return false;
        }
    }
    more
}

fn is_rust_decl(header: &str) -> bool {
    let mut text = header.trim_start();
    if let Some(rest) = consume_word(text, "pub") {
        text = rest.trim_start();
        if let Some(rest) = text.strip_prefix('(')
            && let Some(end) = rest.find(')')
        {
            text = rest[end + 1..].trim_start();
        }
    }
    loop {
        let mut advanced = None;
        for word in RUST_MODS {
            if let Some(rest) = consume_word(text, word) {
                advanced = Some(rest.trim_start());
                break;
            }
        }
        let Some(rest) = advanced else {
            break;
        };
        text = rest;
    }
    RUST_KINDS
        .iter()
        .any(|word| consume_word(text, word).is_some())
}

fn is_go_decl(header: &str) -> bool {
    let text = header.trim_start();
    if consume_word(text, "func").is_some() {
        return true;
    }
    let Some(rest) = consume_word(text, "type") else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(rest) = take_word(rest) else {
        return false;
    };
    let mut rest = rest.trim_start();
    if let Some(stripped) = rest.strip_prefix('[')
        && let Some(end) = stripped.find(']')
    {
        rest = stripped[end + 1..].trim_start();
    }
    consume_word(rest, "struct").is_some() || consume_word(rest, "interface").is_some()
}

fn is_js_header(header: &str) -> bool {
    if is_js_decl(header) || is_arrow_decl(header, Family::Js) {
        return true;
    }
    is_method_header(header, Family::Js)
}

fn is_js_decl(header: &str) -> bool {
    let mut text = header.trim_start();
    for word in ["export", "default", "declare", "abstract", "async"] {
        text = optional_word(text, word);
    }
    [
        "function",
        "class",
        "interface",
        "enum",
        "namespace",
        "module",
    ]
    .iter()
    .any(|word| consume_word(text, word).is_some())
}

fn optional_word<'a>(text: &'a str, word: &str) -> &'a str {
    let text = text.trim_start();
    consume_word(text, word).map_or(text, str::trim_start)
}

fn is_c_header(header: &str) -> bool {
    let stripped = strip_leading_template(header);
    let text = optional_word(stripped, "inline");
    if ["namespace", "class", "struct", "union"]
        .iter()
        .any(|word| consume_word(text, word).is_some())
    {
        return true;
    }
    if consume_word(text, "enum").is_some() {
        return true;
    }
    is_method_header(stripped, Family::C)
}

fn strip_leading_template(header: &str) -> &str {
    let trimmed = header.trim_start();
    let Some(rest) = consume_word(trimmed, "template") else {
        return header.trim();
    };
    let rest = rest.trim_start();
    let Some(rest) = rest.strip_prefix('<') else {
        return header.trim();
    };
    let mut depth = 1i32;
    for (offset, ch) in rest.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    let after = offset + ch.len_utf8();
                    return rest[after..].trim();
                }
            }
            _ => {}
        }
    }
    header.trim()
}

fn is_swift_header(header: &str) -> bool {
    let mut text = header.trim_start();
    loop {
        let mut advanced = None;
        for word in SWIFT_MODS {
            if let Some(rest) = consume_word(text, word) {
                advanced = Some(rest.trim_start());
                break;
            }
        }
        let Some(rest) = advanced else {
            break;
        };
        text = rest;
    }
    if SWIFT_KINDS
        .iter()
        .any(|word| consume_word(text, word).is_some())
    {
        return true;
    }
    is_method_header(header, Family::Swift)
}

fn is_java_header(header: &str) -> bool {
    let mut text = header.trim_start();
    loop {
        let mut advanced = None;
        for word in JAVA_MODS {
            if let Some(rest) = consume_word(text, word) {
                advanced = Some(rest.trim_start());
                break;
            }
        }
        let Some(rest) = advanced else {
            break;
        };
        text = rest;
    }
    if JAVA_KINDS
        .iter()
        .any(|word| consume_word(text, word).is_some())
    {
        return true;
    }
    is_method_header(header, Family::Java)
}

fn is_generic_header(header: &str) -> bool {
    if is_generic_decl(header) || is_rust_decl(header) || is_go_decl(header) {
        return true;
    }
    if !parens_balanced(header, Family::Generic) || starts_control(header) || starts_reject(header)
    {
        return false;
    }
    is_generic_method(header)
}

fn is_generic_decl(header: &str) -> bool {
    let mut text = header.trim_start();
    text = optional_word(text, "export");
    text = optional_word(text, "default");
    if let Some(rest) = consume_word(text, "pub") {
        text = rest.trim_start();
        if let Some(rest) = text.strip_prefix('(')
            && let Some(end) = rest.find(')')
        {
            text = rest[end + 1..].trim_start();
        }
    }
    loop {
        let mut advanced = None;
        for word in GENERIC_MODS {
            if let Some(rest) = consume_word(text, word) {
                advanced = Some(rest.trim_start());
                break;
            }
        }
        let Some(rest) = advanced else {
            break;
        };
        text = rest;
    }
    GENERIC_KINDS
        .iter()
        .any(|word| consume_word(text, word).is_some())
}

fn is_method_header(header: &str, family: Family) -> bool {
    if !header.contains('(') || !parens_balanced(header, family) {
        return false;
    }
    if starts_control(header) || starts_reject(header) {
        return false;
    }
    has_name_call(header)
}

fn is_arrow_decl(header: &str, family: Family) -> bool {
    let header = header.trim();
    if !header.ends_with("=>") || !parens_balanced(header, family) {
        return false;
    }
    let mut text = optional_word(header, "export");
    if ["const", "let", "var"]
        .iter()
        .any(|word| consume_word(text, word).is_some())
    {
        return true;
    }
    text = header.trim_start();
    loop {
        let mut advanced = None;
        for word in [
            "public",
            "private",
            "protected",
            "static",
            "readonly",
            "async",
            "override",
        ] {
            if let Some(rest) = consume_word(text, word) {
                advanced = Some(rest.trim_start());
                break;
            }
        }
        let Some(rest) = advanced else {
            break;
        };
        text = rest;
    }
    let Some(rest) = take_name(text) else {
        return false;
    };
    rest.trim_start().starts_with('=')
}

fn is_generic_method(header: &str) -> bool {
    let mut text = header.trim();
    loop {
        let mut advanced = None;
        for word in [
            "async",
            "static",
            "public",
            "private",
            "protected",
            "export",
            "default",
        ] {
            if let Some(rest) = consume_word(text, word) {
                advanced = Some(rest.trim_start());
                break;
            }
        }
        let Some(rest) = advanced else {
            break;
        };
        text = rest;
    }
    let Some(rest) = take_name(text.trim_start()) else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(rest) = rest.strip_prefix('(') else {
        return false;
    };
    let Some(end) = rest.find(')') else {
        return false;
    };
    if rest[..end].contains(';') {
        return false;
    }
    let after = rest[end + 1..].trim();
    if after.is_empty() {
        return true;
    }
    ["const", "override", "noexcept"]
        .iter()
        .any(|word| consume_word(after, word).is_some_and(|rest| rest.trim().is_empty()))
}

fn has_name_call(header: &str) -> bool {
    let mut rest = header;
    while !rest.is_empty() {
        if rest.chars().next().is_some_and(is_name_char) {
            let Some(after) = take_name(rest) else {
                return false;
            };
            if after.trim_start().starts_with('(') {
                return true;
            }
            rest = after;
            continue;
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        rest = &rest[ch.len_utf8()..];
    }
    false
}

fn take_word(text: &str) -> Option<&str> {
    let mut chars = text.chars();
    let first = chars.next()?;
    if !is_word_char(first) {
        return None;
    }
    let mut len = first.len_utf8();
    for ch in chars {
        if !is_word_char(ch) {
            break;
        }
        len += ch.len_utf8();
    }
    Some(&text[len..])
}

fn take_name(text: &str) -> Option<&str> {
    let mut chars = text.chars();
    let first = chars.next()?;
    if !is_name_char(first) {
        return None;
    }
    let mut len = first.len_utf8();
    for ch in chars {
        if !is_name_char(ch) {
            break;
        }
        len += ch.len_utf8();
    }
    Some(&text[len..])
}
