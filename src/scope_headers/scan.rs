//! Linear scope scan. A line longer than a few kilobytes is abandoned.

use super::Family;
use super::Scope;
use super::classify::MAX_SCOPE_LINE;
use super::classify::extract_header;
use super::classify::is_scope_header;
use super::classify::leading_whitespace;
use super::classify::normalize_label;

const REGEX_BEFORE: &[&str] = &[
    "return",
    "case",
    "throw",
    "typeof",
    "delete",
    "await",
    "yield",
    "void",
    "in",
    "of",
    "instanceof",
];

pub(super) fn scan_family(source: &str, family: Family) -> Vec<Scope> {
    let lines = split_source_lines(source);
    if lines.iter().any(|line| line.len() > MAX_SCOPE_LINE) {
        return Vec::new();
    }
    if family == Family::Python {
        scan_python(&lines)
    } else {
        scan_braces(source, &lines, family)
    }
}

pub(super) fn split_source_lines(source: &str) -> Vec<&str> {
    if source.is_empty() {
        return Vec::new();
    }
    let bytes = source.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'\n' || bytes[index] == b'\r' {
            lines.push(&source[start..index]);
            if bytes[index] == b'\r' && bytes.get(index + 1) == Some(&b'\n') {
                index += 2;
            } else {
                index += 1;
            }
            start = index;
        } else {
            index += 1;
        }
    }
    if start < bytes.len() {
        lines.push(&source[start..]);
    }
    lines
}

fn scan_python(lines: &[&str]) -> Vec<Scope> {
    let mut scopes = Vec::new();
    let mut stack: Vec<PyFrame> = Vec::new();
    let mut triple: Option<String> = None;
    for (index, line) in lines.iter().enumerate() {
        let line_no = line_number(index);
        let started_inside = triple.is_some();
        let masked = mask_python_line(line, triple.as_deref());
        triple = masked.triple;
        if started_inside || masked.code.trim().is_empty() {
            continue;
        }
        let indent = indent_of(line);
        while stack.last().is_some_and(|frame| frame.indent >= indent) {
            let closed = stack.pop().expect("frame was just checked");
            scopes.push(Scope {
                start_line: closed.start_line,
                end_line: line_no.saturating_sub(1).max(1),
                label: closed.label,
            });
        }
        if is_python_header(masked.code.trim()) {
            stack.push(PyFrame {
                indent,
                start_line: line_no,
                label: python_signature(lines, index),
            });
        }
    }
    let end = line_number(lines.len().saturating_sub(1));
    while let Some(closed) = stack.pop() {
        scopes.push(Scope {
            start_line: closed.start_line,
            end_line: end,
            label: closed.label,
        });
    }
    scopes
}

struct PyFrame {
    indent: usize,
    start_line: u32,
    label: String,
}

fn is_python_header(code: &str) -> bool {
    let code = code.trim_start();
    if let Some(rest) = code.strip_prefix("async") {
        if !rest.starts_with([' ', '\t']) {
            return false;
        }
        let rest = rest.trim_start();
        return rest.starts_with("def")
            && rest.strip_prefix("def").is_some_and(|after| {
                after.starts_with(char::is_whitespace) && !after.trim().is_empty()
            });
    }
    if let Some(rest) = code.strip_prefix("def") {
        return rest.starts_with(char::is_whitespace) && !rest.trim().is_empty();
    }
    if let Some(rest) = code.strip_prefix("class") {
        return rest.starts_with(char::is_whitespace) && !rest.trim().is_empty();
    }
    false
}

fn python_signature(lines: &[&str], start: usize) -> String {
    let lead = leading_whitespace(lines[start]);
    let mut parts = Vec::new();
    let mut triple = None;
    let mut paren = 0i32;
    let last = (start + 16).min(lines.len());
    for line in &lines[start..last] {
        let masked = mask_python_line(line, triple.as_deref());
        triple = masked.triple;
        parts.push(line.trim());
        if triple.is_some() {
            continue;
        }
        let mut finished = false;
        for ch in masked.code.chars() {
            match ch {
                '(' | '[' | '{' => paren += 1,
                ')' | ']' | '}' => paren = (paren - 1).max(0),
                ':' if paren == 0 => {
                    finished = true;
                    break;
                }
                _ => {}
            }
        }
        if finished {
            break;
        }
    }
    format!("{lead}{}", normalize_label(&parts.join(" ")))
}

struct Masked {
    code: String,
    triple: Option<String>,
}

fn mask_python_line(line: &str, incoming: Option<&str>) -> Masked {
    let mut code = String::new();
    let mut triple = incoming.map(str::to_owned);
    let mut index = 0usize;
    let bytes = line.as_bytes();
    while index < line.len() {
        if let Some(token) = triple.clone() {
            if line[index..].starts_with(&token) {
                code.push_str(&" ".repeat(token.len()));
                index += token.len();
                triple = None;
            } else {
                code.push(' ');
                index += char_len_at(line, index);
            }
            continue;
        }
        let prefix = python_prefix_len(line, index);
        let quote_at = index + prefix;
        let quote = bytes.get(quote_at).copied();
        if prefix > 0 || quote == Some(b'"') || quote == Some(b'\'') {
            let Some(quote) = quote else {
                code.push_str(&line[index..]);
                break;
            };
            if quote != b'"' && quote != b'\'' {
                code.push(char_at(line, index));
                index += char_len_at(line, index);
                continue;
            }
            let token = if quote == b'"' { "\"\"\"" } else { "'''" };
            if line[quote_at..].starts_with(token) {
                code.push_str(&" ".repeat(prefix));
                if let Some(end) = line[quote_at + 3..].find(token) {
                    let close = quote_at + 3 + end;
                    code.push_str(&" ".repeat(close + 3 - quote_at));
                    index = close + 3;
                } else {
                    code.push_str(&" ".repeat(line.len() - quote_at));
                    triple = Some(token.to_owned());
                    break;
                }
                continue;
            }
            code.push_str(&" ".repeat(prefix));
            index = quote_at + 1;
            let mut closed = false;
            while index < line.len() {
                if bytes[index] == b'\\' {
                    code.push(' ');
                    index += 1;
                    if index < line.len() {
                        code.push(' ');
                        index += char_len_at(line, index);
                    }
                    continue;
                }
                if bytes[index] == quote {
                    code.push(' ');
                    index += 1;
                    closed = true;
                    break;
                }
                code.push(' ');
                index += char_len_at(line, index);
            }
            if !closed {
                break;
            }
            continue;
        }
        if bytes[index] == b'#' {
            code.push_str(&" ".repeat(line.len() - index));
            break;
        }
        let ch = char_at(line, index);
        code.push(ch);
        index += ch.len_utf8();
    }
    Masked { code, triple }
}

fn python_prefix_len(line: &str, index: usize) -> usize {
    let bytes = line.as_bytes();
    let mut cursor = index;
    while cursor < bytes.len() && cursor - index < 4 && b"rRuUbBfF".contains(&bytes[cursor]) {
        cursor += 1;
    }
    if cursor == index {
        return 0;
    }
    if matches!(bytes.get(cursor), Some(b'"' | b'\'')) {
        cursor - index
    } else {
        0
    }
}

fn indent_of(line: &str) -> usize {
    let mut width = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => width += 1,
            '\t' => width += 8,
            _ => break,
        }
    }
    width
}

fn line_number(index: usize) -> u32 {
    u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX)
}

fn char_at(text: &str, index: usize) -> char {
    text[index..].chars().next().unwrap_or(' ')
}

fn char_len_at(text: &str, index: usize) -> usize {
    text[index..].chars().next().map_or(1, char::len_utf8)
}

enum OpenText {
    Line,
    Block,
    Quote(char),
    Template,
    Raw { hashes: usize },
    GoRaw,
    Text,
    CppRaw { end: String },
}

enum Frame {
    Scope { start_line: u32, label: String },
    Block,
    Template,
}

struct BraceScan<'a> {
    source: &'a str,
    lines: &'a [&'a str],
    family: Family,
    scopes: Vec<Scope>,
    braces: Vec<Frame>,
    strings: Vec<OpenText>,
    pp_base: Vec<usize>,
    index: usize,
    line: u32,
    line_start: usize,
    last_code: Option<char>,
    last_word: String,
    ident: String,
}

fn scan_braces(source: &str, lines: &[&str], family: Family) -> Vec<Scope> {
    let mut scan = BraceScan {
        source,
        lines,
        family,
        scopes: Vec::new(),
        braces: Vec::new(),
        strings: Vec::new(),
        pp_base: Vec::new(),
        index: 0,
        line: 1,
        line_start: 0,
        last_code: None,
        last_word: String::new(),
        ident: String::new(),
    };
    scan.drive();
    scan.scopes
}

impl BraceScan<'_> {
    fn drive(&mut self) {
        while self.index < self.source.len() {
            if self.consume_newline() || self.consume_open_string() || self.consume_special() {
                continue;
            }
            let Some(ch) = self.peek() else {
                break;
            };
            if ch == '{' {
                let col = self.index.saturating_sub(self.line_start);
                self.push_scope(col);
                self.note_code('{');
                self.index += 1;
                continue;
            }
            if ch == '}' {
                self.close_brace();
                self.note_code('}');
                self.index += 1;
                continue;
            }
            self.note_code(ch);
            self.bump();
        }
        let end = line_number(self.lines.len().saturating_sub(1));
        for frame in self.braces.drain(..).rev() {
            if let Frame::Scope { start_line, label } = frame {
                self.scopes.push(Scope {
                    start_line,
                    end_line: end,
                    label,
                });
            }
        }
    }

    fn peek(&self) -> Option<char> {
        self.source[self.index..].chars().next()
    }

    fn bump(&mut self) {
        let len = self
            .source
            .get(self.index..)
            .and_then(|rest| rest.chars().next())
            .map_or(1, char::len_utf8);
        self.index = self.index.saturating_add(len).min(self.source.len());
    }

    fn consume_newline(&mut self) -> bool {
        let Some(ch) = self.peek() else {
            return false;
        };
        if ch != '\n' && ch != '\r' {
            return false;
        }
        if ch == '\r' && self.source.as_bytes().get(self.index + 1) == Some(&b'\n') {
            self.index += 1;
        }
        if matches!(self.family, Family::Js | Family::Generic)
            && matches!(self.strings.last(), Some(OpenText::Quote('\'')))
        {
            self.strings.pop();
        }
        if matches!(self.strings.last(), Some(OpenText::Line)) {
            self.strings.pop();
        }
        self.line = self.line.saturating_add(1);
        self.index += 1;
        self.line_start = self.index;
        self.flush_ident();
        true
    }

    fn consume_open_string(&mut self) -> bool {
        if self.strings.is_empty() {
            return false;
        }
        if matches!(self.strings.last(), Some(OpenText::Line)) {
            self.bump();
            return true;
        }
        if matches!(self.strings.last(), Some(OpenText::Block)) {
            if self.starts_with("*/") {
                self.strings.pop();
                self.index += 2;
                self.last_code = Some('/');
            } else {
                self.bump();
            }
            return true;
        }
        let quote = match self.strings.last() {
            Some(OpenText::Quote(quote)) => Some(*quote),
            _ => None,
        };
        if let Some(quote) = quote {
            if self.peek() == Some('\\') {
                self.index += 1;
                self.bump();
                return true;
            }
            if self.peek() == Some(quote) {
                self.strings.pop();
                self.index += 1;
                self.last_code = Some(quote);
                return true;
            }
            self.bump();
            return true;
        }
        if matches!(self.strings.last(), Some(OpenText::Template)) {
            if self.peek() == Some('\\') {
                self.index += 1;
                self.bump();
                return true;
            }
            if self.peek() == Some('`') {
                self.strings.pop();
                self.index += 1;
                self.last_code = Some('`');
                return true;
            }
            if self.starts_with("${") {
                self.braces.push(Frame::Template);
                self.strings.pop();
                self.index += 2;
                self.last_code = Some('{');
                return true;
            }
            self.bump();
            return true;
        }
        if let Some(hashes) = self.raw_hashes() {
            if self.peek() == Some('"') && self.hash_run(self.index + 1) >= hashes {
                self.strings.pop();
                self.index += 1 + hashes;
                self.last_code = Some('"');
                return true;
            }
            self.bump();
            return true;
        }
        if matches!(self.strings.last(), Some(OpenText::GoRaw)) {
            if self.peek() == Some('`') {
                self.strings.pop();
                self.index += 1;
                self.last_code = Some('`');
            } else {
                self.bump();
            }
            return true;
        }
        if matches!(self.strings.last(), Some(OpenText::Text)) {
            if self.starts_with("\"\"\"") {
                self.strings.pop();
                self.index += 3;
                self.last_code = Some('"');
            } else {
                self.bump();
            }
            return true;
        }
        if self.cpp_raw_end() {
            return true;
        }
        false
    }

    fn raw_hashes(&self) -> Option<usize> {
        match self.strings.last() {
            Some(OpenText::Raw { hashes }) => Some(*hashes),
            _ => None,
        }
    }

    fn hash_run(&self, at: usize) -> usize {
        self.source.as_bytes().get(at..).map_or(0, |bytes| {
            bytes.iter().take_while(|byte| **byte == b'#').count()
        })
    }

    fn cpp_raw_end(&mut self) -> bool {
        let Some(end) = self.cpp_end_pattern() else {
            return false;
        };
        if self.source[self.index..].starts_with(&end) {
            let len = end.len();
            self.strings.pop();
            self.index += len;
            self.last_code = Some('"');
        } else {
            self.bump();
        }
        true
    }

    fn cpp_end_pattern(&self) -> Option<String> {
        match self.strings.last() {
            Some(OpenText::CppRaw { end }) => Some(end.clone()),
            _ => None,
        }
    }

    fn consume_special(&mut self) -> bool {
        let Some(ch) = self.peek() else {
            return false;
        };
        if self.family == Family::C && ch == '#' && self.column_is_blank() {
            self.apply_preprocessor(self.index);
            self.strings.push(OpenText::Line);
            self.index += 1;
            self.flush_ident();
            return true;
        }
        if self.starts_with("//") {
            self.strings.push(OpenText::Line);
            self.index += 2;
            self.flush_ident();
            return true;
        }
        if self.starts_with("/*") {
            self.strings.push(OpenText::Block);
            self.index += 2;
            self.flush_ident();
            return true;
        }
        if self.try_regex() || self.try_string() {
            return true;
        }
        false
    }

    fn try_regex(&mut self) -> bool {
        if !matches!(self.family, Family::Js | Family::Generic) || self.peek() != Some('/') {
            return false;
        }
        let next = self.char_after(1);
        if next == Some('/') || next == Some('*') {
            return false;
        }
        self.flush_ident();
        let word = self.last_word.clone();
        let can = self
            .last_code
            .is_none_or(|prev| "([{:;,=!?&|+-*%<>~^".contains(prev));
        if self.last_code == Some('<') || !(can || REGEX_BEFORE.contains(&word.as_str())) {
            return false;
        }
        self.index += 1;
        let mut in_class = false;
        while self.index < self.source.len() {
            let Some(rx) = self.peek() else {
                break;
            };
            if rx == '\n' || rx == '\r' {
                break;
            }
            if rx == '\\' {
                self.index += 1;
                self.bump();
                continue;
            }
            if rx == '[' {
                in_class = true;
            } else if rx == ']' {
                in_class = false;
            } else if rx == '/' && !in_class {
                self.index += 1;
                break;
            }
            self.bump();
        }
        self.last_code = Some('/');
        self.last_word.clear();
        self.ident.clear();
        true
    }

    fn try_string(&mut self) -> bool {
        let Some(ch) = self.peek() else {
            return false;
        };
        let prev_ident = self.prev_char().is_some_and(is_ident_char);
        if self.family == Family::Rust && !prev_ident && self.match_rust_literal() {
            return true;
        }
        if self.family == Family::C && ch == 'R' && self.char_after(1) == Some('"') && !prev_ident {
            return self.match_cpp_raw();
        }
        if matches!(self.family, Family::Java | Family::C) && self.starts_with("\"\"\"") {
            self.strings.push(OpenText::Text);
            self.index += 3;
            self.flush_ident();
            return true;
        }
        if ch == '\'' && self.family == Family::Js {
            let next = self.char_after(1);
            if prev_ident && next.is_some_and(is_ident_char) {
                self.index += 1;
                self.last_code = Some('\'');
                self.flush_ident();
                return true;
            }
            self.strings.push(OpenText::Quote('\''));
            self.index += 1;
            self.flush_ident();
            return true;
        }
        if ch == '"' {
            self.strings.push(OpenText::Quote('"'));
            self.index += 1;
            self.flush_ident();
            return true;
        }
        if ch == '\''
            && matches!(
                self.family,
                Family::C | Family::Java | Family::Go | Family::Generic
            )
        {
            self.skip_char_literal();
            return true;
        }
        if ch == '`' && matches!(self.family, Family::Js | Family::Generic) {
            self.strings.push(OpenText::Template);
            self.index += 1;
            self.flush_ident();
            return true;
        }
        if ch == '`' && self.family == Family::Go {
            self.strings.push(OpenText::GoRaw);
            self.index += 1;
            self.flush_ident();
            return true;
        }
        false
    }

    fn match_rust_literal(&mut self) -> bool {
        let mut cursor = self.index;
        let bytes = self.source.as_bytes();
        if matches!(bytes.get(cursor), Some(b'b' | b'c'))
            && matches!(bytes.get(cursor + 1), Some(b'r' | b'"' | b'\''))
        {
            cursor += 1;
        }
        if bytes.get(cursor) == Some(&b'r') {
            let mut hashes = 0usize;
            let mut hash_at = cursor + 1;
            while bytes.get(hash_at) == Some(&b'#') {
                hashes += 1;
                hash_at += 1;
            }
            if bytes.get(hash_at) == Some(&b'"') {
                self.strings.push(OpenText::Raw { hashes });
                self.index = hash_at + 1;
                self.flush_ident();
                return true;
            }
        }
        if bytes.get(cursor) == Some(&b'"') {
            self.strings.push(OpenText::Quote('"'));
            self.index = cursor + 1;
            return true;
        }
        if bytes.get(cursor) == Some(&b'\'') {
            let next = bytes.get(cursor + 1).copied();
            let next2 = bytes.get(cursor + 2).copied();
            if next == Some(b'\\') {
                let mut end = cursor + 2;
                while end < bytes.len() && bytes[end] != b'\'' && bytes[end] != b'\n' {
                    end += 1;
                }
                if bytes.get(end) == Some(&b'\'') {
                    end += 1;
                }
                self.index = end;
                self.last_code = Some('\'');
                self.flush_ident();
                return true;
            }
            if next2 == Some(b'\'') {
                self.index = cursor + 3;
                self.last_code = Some('\'');
                self.flush_ident();
                return true;
            }
            self.index = cursor + 1;
            return true;
        }
        false
    }

    fn match_cpp_raw(&mut self) -> bool {
        let bytes = self.source.as_bytes();
        let mut cursor = self.index + 2;
        let mut delim = String::new();
        while cursor < bytes.len() && bytes[cursor] != b'(' && delim.len() < 16 {
            if bytes[cursor] == b'\n' || bytes[cursor] == b'"' {
                break;
            }
            delim.push(char::from(bytes[cursor]));
            cursor += 1;
        }
        if bytes.get(cursor) == Some(&b'(') {
            let mut end = String::from(")");
            end.push_str(&delim);
            end.push('"');
            self.strings.push(OpenText::CppRaw { end });
            self.index = cursor + 1;
            self.flush_ident();
            return true;
        }
        false
    }

    fn skip_char_literal(&mut self) {
        self.index += 1;
        let bytes = self.source.as_bytes();
        while self.index < bytes.len() {
            if bytes[self.index] == b'\\' {
                self.index += 2;
                continue;
            }
            if bytes[self.index] == b'\''
                || bytes[self.index] == b'\n'
                || bytes[self.index] == b'\r'
            {
                if bytes[self.index] == b'\'' {
                    self.index += 1;
                }
                break;
            }
            self.index += 1;
        }
        self.last_code = Some('\'');
        self.flush_ident();
    }

    fn push_scope(&mut self, col: usize) {
        let line_index = usize::try_from(self.line.saturating_sub(1)).unwrap_or(0);
        if let Some(header) = extract_header(self.lines, line_index, col, self.family)
            && is_scope_header(&header.text, self.family)
        {
            let mut label = header.lead;
            label.push_str(&normalize_label(&header.text));
            self.braces.push(Frame::Scope {
                start_line: header.start_line,
                label,
            });
        } else {
            self.braces.push(Frame::Block);
        }
    }

    fn close_brace(&mut self) {
        let Some(frame) = self.braces.pop() else {
            return;
        };
        match frame {
            Frame::Template => self.strings.push(OpenText::Template),
            Frame::Scope { start_line, label } => {
                let len = line_number(self.lines.len().saturating_sub(1));
                self.scopes.push(Scope {
                    start_line,
                    end_line: self.line.max(1).min(len),
                    label,
                });
            }
            Frame::Block => {}
        }
    }

    fn apply_preprocessor(&mut self, at: usize) {
        let word: String = self
            .source
            .get(at + 1..)
            .unwrap_or("")
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .collect();
        match word.to_ascii_lowercase().as_str() {
            "if" | "ifdef" | "ifndef" => self.pp_base.push(self.braces.len()),
            "else" | "elif" | "elifdef" | "elifndef" => {
                if let Some(&base) = self.pp_base.last() {
                    self.braces.truncate(base);
                }
            }
            "endif" => {
                self.pp_base.pop();
            }
            _ => {}
        }
    }

    fn column_is_blank(&self) -> bool {
        self.source
            .get(self.line_start..self.index)
            .is_some_and(|text| text.bytes().all(|byte| byte == b' ' || byte == b'\t'))
    }

    fn note_code(&mut self, ch: char) {
        if is_ident_char(ch) {
            self.ident.push(ch);
            self.last_code = Some(ch);
            return;
        }
        self.flush_ident();
        if !ch.is_whitespace() {
            self.last_code = Some(ch);
            if ch != '.' && ch != ':' {
                self.last_word.clear();
            }
        }
    }

    fn flush_ident(&mut self) {
        if !self.ident.is_empty() {
            self.last_word = std::mem::take(&mut self.ident);
        }
    }

    fn starts_with(&self, pat: &str) -> bool {
        self.source[self.index..].starts_with(pat)
    }

    fn char_after(&self, chars: usize) -> Option<char> {
        self.source[self.index..].chars().nth(chars)
    }

    fn prev_char(&self) -> Option<char> {
        if self.index == 0 {
            return None;
        }
        let mut at = self.index - 1;
        while at > 0 && !self.source.is_char_boundary(at) {
            at -= 1;
        }
        self.source[at..].chars().next()
    }
}

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'
}
