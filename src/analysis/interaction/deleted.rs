//! Fallback for deleted lines whose complete Before file is unavailable.
use crate::diff::{DiffLine, LineKind};

/// The added span at `start` replaces a removed definition of `name`.
pub(crate) fn replaced_same_definition(lines: &[DiffLine], name: &str, start: u32) -> bool {
    let Some(index) = lines.iter().position(|line| line.new_no == Some(start)) else {
        return false;
    };
    let mut cursor = index;
    while cursor > 0 {
        cursor -= 1;
        match lines[cursor].kind {
            LineKind::Removed => {
                if defines_name(&lines[cursor].text, name) {
                    return true;
                }
            }
            LineKind::HunkHeader | LineKind::Added | LineKind::Context => break,
        }
    }
    false
}

pub(crate) fn symbol_was_deleted(lines: &[DiffLine], name: &str) -> bool {
    let mut removed = false;
    let mut added = false;
    for line in lines {
        if !defines_name(&line.text, name) {
            continue;
        }
        match line.kind {
            LineKind::Removed => removed = true,
            LineKind::Added => added = true,
            LineKind::Context => return false,
            LineKind::HunkHeader => {}
        }
    }
    removed && !added
}

fn defines_name(line: &str, name: &str) -> bool {
    preceded_by(line, name, is_def_keyword)
}

fn defines_fn(line: &str, name: &str) -> bool {
    preceded_by(line, name, |word| matches!(word, "fn" | "function"))
}

/// A deleted line may name a function missing from the After symbol index.
/// Accept its definition directly. For a call, look for a matching symbol
/// in the index or a single definition in the available Before lines.
pub(crate) fn offers_calls(
    index: &crate::symbols::SymbolIndex,
    file: &str,
    name: &str,
    line_text: &str,
    diff_lines: &[DiffLine],
) -> bool {
    if crate::symbols::is_path_keyword(name) {
        return false;
    }
    if defines_fn(line_text, name) {
        return true;
    }
    if index.shows_toolbar_named(name, file) {
        return true;
    }
    let mut defs = 0usize;
    for line in diff_lines {
        if !matches!(line.kind, LineKind::Removed | LineKind::Context) {
            continue;
        }
        if defines_fn(&line.text, name) {
            defs += 1;
            if defs > 1 {
                return false;
            }
        }
    }
    defs == 1
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch| !unicode_ident::is_xid_continue(ch))
        .filter(|word| !word.is_empty())
}

fn preceded_by(line: &str, name: &str, keyword: impl Fn(&str) -> bool) -> bool {
    let mut previous = "";
    for word in words(line) {
        if word == name && keyword(previous) {
            return true;
        }
        previous = word;
    }
    false
}

/// Prefer the name of a declaration to other identifiers on a deleted line.
pub(crate) fn deleted_line_query(text: &str) -> Option<String> {
    let mut first = None;
    let mut declaration = false;
    for word in words(text) {
        if !is_def_keyword(word) && word.starts_with(super::is_ident_start) {
            if declaration {
                return Some(word.to_owned());
            }
            first.get_or_insert(word);
        }
        declaration = is_def_keyword(word);
    }
    first.map(str::to_owned)
}

fn is_def_keyword(word: &str) -> bool {
    matches!(
        word,
        "fn" | "function"
            | "func"
            | "def"
            | "class"
            | "struct"
            | "enum"
            | "trait"
            | "type"
            | "interface"
            | "const"
            | "let"
            | "var"
            | "impl"
            | "mod"
            | "union"
            | "macro"
            | "namespace"
            | "module"
    )
}
