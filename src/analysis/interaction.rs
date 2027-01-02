//! Classify a position against the displayed revision. This only reads data
//! produced by background workers. A missing highlight is not a syntax node.
pub(crate) mod deleted;

use super::AnalyzerKind;
use crate::highlight::{TokenKind, TokenSpan};
use crate::symbols::{NameRole, SymbolIndex, is_path_keyword};

/// Only include a definition that belongs to the displayed file and source side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ExplainTarget {
    pub kind: &'static str,
    pub definition: Option<(u32, u32)>,
}

impl ExplainTarget {
    pub(crate) const SYMBOL: Self = Self {
        kind: "symbol",
        definition: None,
    };

    pub(crate) fn resolved(symbol: &crate::symbols::Symbol, file: &str) -> Self {
        let kind = match symbol.kind.as_str() {
            "function" => "function",
            "binding" => "variable",
            "module" => "module",
            "field" => "field",
            "const" => "constant",
            "struct" | "enum" | "type" | "class" | "interface" | "trait" => "type",
            _ => "symbol",
        };
        Self {
            kind,
            definition: (symbol.path == file).then_some((symbol.start_line, symbol.end_line)),
        }
    }
}

/// Each action depends on the hovered occurrence. For example, a module
/// keyword can have a definition without a reference list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Actions {
    pub kind: Kind,
    pub calls: bool,
    pub references: bool,
    pub definition: bool,
    pub explain: Option<ExplainTarget>,
}

impl Actions {
    // Explain can join an existing navigation or type hover, but cannot open one.
    pub(crate) fn has_navigation(self) -> bool {
        self.calls || self.references || self.definition
    }

    pub(crate) fn has_actions(self) -> bool {
        self.has_navigation() || self.explain.is_some()
    }
}

/// Navigation is more restrictive than server hover. For example, Rust
/// primitives have hover information without an indexed declaration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Kind {
    #[default]
    Unclassified,
    Text,
    TypeOnly,
    Identifier,
}

impl Kind {
    pub(crate) fn supports_type(self) -> bool {
        matches!(self, Self::Identifier | Self::TypeOnly)
    }
}

/// The half-open range uses zero-based Unicode scalar offsets. The symbol
/// index uses the zero-based UTF-8 byte column of the same name.
pub(crate) struct Target<'a> {
    pub name: &'a str,
    pub start_scalar: usize,
    pub end_scalar: usize,
    pub byte_column: u32,
    pub role: NameRole,
    pub actions: Actions,
}

/// Text and syntax for a position in a file view or diff view. Use the path
/// and symbol index for the source side. A source line is numbered from one.
/// A patch hunk header or a deleted line without a source mapping has no number.
#[derive(Clone, Copy)]
pub(crate) struct SourceLine<'a> {
    pub file: &'a str,
    pub number: Option<u32>,
    pub diff_kind: Option<crate::diff::LineKind>,
    pub text: &'a str,
    pub tokens: &'a [TokenSpan],
    pub index: Option<&'a SymbolIndex>,
}

impl<'a> SourceLine<'a> {
    fn indexed(self) -> Option<(&'a SymbolIndex, u32)> {
        Some((self.index?, self.number?))
    }

    fn kind(self, byte: u32, end: usize) -> Kind {
        // Highlight queries can color a whole template, including expressions.
        if self
            .indexed()
            .is_some_and(|(index, line)| index.identifier_at(self.file, line, byte))
        {
            return Kind::Identifier;
        }
        if self.tokens.is_empty() {
            return Kind::Unclassified;
        }
        for token in self.tokens {
            if token.start <= byte && end <= crate::idx(token.end) {
                match token.kind {
                    TokenKind::String
                    | TokenKind::Comment
                    | TokenKind::Keyword
                    | TokenKind::Number => return Kind::Text,
                    _ => (),
                }
            }
        }
        Kind::TypeOnly
    }

    /// Indexed occurrence marks may refer to interpolations inside a string.
    pub(crate) fn allows_mark(self, start: usize, end: usize) -> bool {
        self.kind(
            column_byte(self.text, start),
            crate::idx(column_byte(self.text, end)),
        ) != Kind::Text
    }

    /// A resolved documentation mention can be pinned even when the menu
    /// has no navigation actions. Only look up the address for an open menu.
    pub(crate) fn menu_target(self, cursor: usize) -> Option<(Target<'a>, Option<String>)> {
        let target = self.target(cursor)?;
        let pin = self.indexed().and_then(|(index, line)| {
            index.symbol_address(self.file, line, target.byte_column, target.name)
        });
        Some((target, pin))
    }

    pub(crate) fn target(self, cursor: usize) -> Option<Target<'a>> {
        if self.diff_kind == Some(crate::diff::LineKind::HunkHeader)
            || (self.number.is_none() && self.diff_kind != Some(crate::diff::LineKind::Removed))
        {
            return None;
        }
        let (name, start, end) = word_at(self.text, cursor)?;
        let column = column_byte(self.text, start);
        let indexed = self.indexed();
        if let Some((index, line)) = indexed
            && index
                .line_text(self.file, line)
                .is_some_and(|s| s != self.text)
        {
            return None;
        }
        let kind = self.kind(column, crate::idx(column) + name.len());
        if kind == Kind::Text
            && !indexed.is_some_and(|(index, line)| {
                index
                    .symbol_address(self.file, line, column, name)
                    .is_some()
            })
        {
            return None;
        }
        let role = indexed.map_or(NameRole::Value, |(idx, line)| {
            idx.role_at(self.file, line, column)
        });
        let mut actions = Actions {
            kind,
            ..Actions::default()
        };
        let rust_path = is_path_keyword(name) && rust_source(self.file);
        if let Some((index, line)) = indexed.filter(|_| kind == Kind::Identifier) {
            let resolved = index
                .resolve_at_column(name, self.file, Some(line), Some(column), role)
                .filter(|hit| hit.unique);
            if rust_path
                && resolved.is_none()
                && !(name == "self" && index.rust_receiver_at(self.file, line, column))
            {
                return None;
            }
            actions.definition = resolved.is_some();
            actions.calls = resolved
                .as_ref()
                .is_some_and(|hit| crate::symbols::toolbar_symbol(name, hit.best));
            actions.references =
                index.offers_references(name, self.file, Some(line), Some(column), role);
            actions.explain = Some(resolved.map_or(ExplainTarget::SYMBOL, |hit| {
                ExplainTarget::resolved(hit.best, self.file)
            }));
        } else if rust_path {
            return None;
        } else if self.number.is_none()
            && kind != Kind::Text
            && let Some(index) = self.index
        {
            actions.calls = deleted::offers_calls(index, self.file, name, self.text, &[]);
        }
        Some(Target {
            name,
            start_scalar: start,
            end_scalar: end,
            byte_column: column,
            role,
            actions,
        })
    }
}

pub(crate) fn rust_source(file: &str) -> bool {
    AnalyzerKind::for_file(file) == Some(AnalyzerKind::Rust)
}

pub(crate) fn column_byte(text: &str, column: usize) -> u32 {
    u32::try_from(
        text.char_indices()
            .nth(column)
            .map_or(text.len(), |(i, _)| i),
    )
    .unwrap_or(u32::MAX)
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || unicode_ident::is_xid_start(ch)
}

fn word_at(text: &str, cursor: usize) -> Option<(&str, usize, usize)> {
    let at = crate::idx(column_byte(text, cursor));
    let left = &text[..at];
    let right = &text[at..];
    let prefix = left.trim_end_matches(unicode_ident::is_xid_continue);
    let suffix = right.trim_start_matches(unicode_ident::is_xid_continue);
    let name = &text[prefix.len()..text.len() - suffix.len()];
    let first = name.chars().next()?;
    if !is_ident_start(first) {
        return None;
    }
    let start = prefix.chars().count();
    Some((name, start, start + name.chars().count()))
}

pub(crate) fn name_span(text: &str, name: &str) -> Option<(usize, usize)> {
    if name.is_empty() {
        return None;
    }
    text.match_indices(name).find_map(|(byte, _)| {
        let (word, start, end) = word_at(text, text[..byte].chars().count())?;
        (name == word).then_some((start, end))
    })
}

pub(crate) fn resolve_call_path<'a>(
    index: &'a crate::symbols::SymbolIndex,
    name: &str,
    from_file: &str,
    at: Option<u32>,
    column: Option<u32>,
    role: crate::symbols::NameRole,
) -> Result<&'a crate::symbols::Symbol, String> {
    if column.is_none()
        && let Some(line) = at
        && let Some(pinned) = index.pin(name, from_file, line)
        && pinned.best.is_function()
    {
        return Ok(pinned.best);
    }
    let resolved = index.resolve_at_column(name, from_file, at, column, role);
    match resolved {
        Some(resolved) if resolved.unique && resolved.best.is_function() => Ok(resolved.best),
        Some(resolved) if !resolved.unique => Err("Several symbols share that name.".to_owned()),
        _ => Err("No function resolved for that name.".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbols::index_repo;
    use crate::test_support::TempDir;

    #[test]
    fn self_field_navigation_uses_the_impl_owner_across_files() {
        use crate::symbols::{ReferenceAccess, ReferenceLookup};

        let temp = TempDir::new("refs-self-field");
        temp.write(
            "src/lib.rs",
            "mod commands;\nstruct View { nav_line_pulse: bool }\nstruct ReviewApp { nav_line_pulse: bool }\n",
        );
        let path = "src/commands.rs";
        temp.write(
            path,
            r"impl crate::ReviewApp {
    fn jump(&mut self) {
        self.nav_line_pulse = true;
    }
    fn active(&self) -> bool {
        let read = || self.nav_line_pulse;
        read()
    }
}
impl crate::View {
    fn active(&self) -> bool { self.nav_line_pulse }
}
",
        );
        let index = index_repo(&temp);
        let source = SourceLine {
            file: path,
            number: Some(3),
            diff_kind: Some(crate::diff::LineKind::Added),
            text: index.line_text(path, 3).unwrap(),
            tokens: &[],
            index: Some(&index),
        };
        let target = source.target(14).unwrap();
        assert_eq!(target.name, "nav_line_pulse");
        assert!(
            target.actions.references,
            "References missing for self field"
        );
        assert!(
            target.actions.definition,
            "no definition jump for self field"
        );
        assert!(!target.actions.calls);
        let lookup = index.references_at(
            target.name,
            path,
            source.number,
            Some(target.byte_column),
            target.role,
        );
        let ReferenceLookup::Ready(list) = lookup else {
            panic!("{lookup:?}");
        };
        assert_eq!((list.path.as_str(), list.line), ("src/lib.rs", 3));
        assert_eq!(
            list.sites
                .iter()
                .map(|site| (site.line, site.access))
                .collect::<Vec<_>>(),
            [(3, ReferenceAccess::Write), (6, ReferenceAccess::Read)]
        );
    }

    #[test]
    fn unicode_identifiers_keep_their_full_spans_for_jumps() {
        let text = "newΔ new\u{301} 1new new";
        assert_eq!(name_span(text, "new"), Some((15, 18)));
        assert_eq!(word_at(text, 3), Some(("newΔ", 0, 4)));
        assert_eq!(name_span(text, "new\u{301}"), Some((5, 9)));
    }

    #[test]
    fn source_language_owns_keywords_and_unicode_name_boundaries() {
        let path = "lib.rs";
        let text = "fn new(from: i32) { let café = from; drop(café); }";
        let dir = TempDir::with_files("code-targets", &[(path, text)]);
        let index = index_repo(&dir);
        let source = SourceLine {
            file: path,
            diff_kind: None,
            number: Some(1),
            text,
            tokens: &[],
            index: Some(&index),
        };
        for name in ["new", "from", "café"] {
            let byte = text.rfind(name).unwrap();
            let pos = text[..byte].chars().count();
            let target = source.target(pos + 1).unwrap();
            assert_eq!(target.name, name);
            assert_eq!(target.start_scalar, pos);
            assert_eq!(target.end_scalar, pos + name.chars().count());
            assert_eq!(crate::idx(target.byte_column), byte);
            assert!(
                target.actions.definition && target.actions.references,
                "{name}"
            );
            assert_eq!(target.actions.calls, name == "new");
        }
        let stale = SourceLine {
            text: "fn new() {}",
            ..source
        };
        assert!(stale.target(4).is_none());
    }

    #[test]
    fn partial_patch_hunks_use_their_own_grammar_while_the_index_is_loading() {
        for (file, text, name, eligible) in [
            ("imports.py", "from pathlib import Path", "from", false),
            ("story.js", "const view = new Definition();", "new", false),
            ("lib.rs", "fn new() -> Self { Self }", "new", true),
            ("lib.rs", "/* 🦀🦀 */ fn new() {}", "new", true),
            (
                "lib.rs",
                "PatchNavigation::File { file, from } => {",
                "from",
                true,
            ),
            ("lib.rs", "let flag = true;", "true", false),
            ("lib.rs", "let flag = false;", "false", false),
            ("lib.rs", "let flag = DEFAULT;", "DEFAULT", true),
            ("lib.rs", "// from", "from", false),
            ("lib.rs", "let value = r#\"from\"#;", "from", false),
        ] {
            let colors = crate::highlight::highlight_source(file, text).unwrap();
            let line = SourceLine {
                file,
                text,
                diff_kind: None,
                number: Some(457),
                tokens: &colors.lines[0],
                index: None,
            };
            let (prefix, _) = text.split_once(name).unwrap();
            let hit = line.target(prefix.chars().count() + 1);
            assert_eq!(
                hit.is_some_and(|t| t.actions.kind.supports_type()),
                eligible,
                "{file} {text}"
            );
        }
    }

    #[test]
    fn a_template_has_one_navigable_use_and_one_literal() {
        let text = "function f(item) { return `item ${item}`; }";
        let file = "test.js";
        let dir = TempDir::with_files("target-template", &[(file, text)]);
        let index = index_repo(&dir);
        let colors = crate::highlight::highlight_source(file, text).unwrap();
        let line = SourceLine {
            file,
            text,
            diff_kind: None,
            number: Some(1),
            tokens: &colors.lines[0],
            index: Some(&index),
        };
        let literal = text.split_once("`item").unwrap().0.chars().count() + 1;
        let expression = text.rsplit_once("item").unwrap().0.chars().count();
        assert!(!line.allows_mark(literal, literal + 4));
        assert!(line.target(literal).is_none());
        assert!(line.allows_mark(expression, expression + 4));
        let actions = line.target(expression).unwrap().actions;
        assert!(actions.definition && actions.references && actions.kind.supports_type());
    }
}
