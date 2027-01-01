//! Sticky scope names for the code view.
//!
//! The scan is lexical and linear. The review window asks which scopes contain
//! the first visible line, then pins at most the three innermost names.

use std::sync::atomic::AtomicBool;

mod classify;
mod scan;

/// How many scope names stay pinned. Outer scopes drop off first.
pub(crate) const MAX_STICKY_SCOPES: usize = 3;

/// Language family the scanner understands. Unknown files use [`Family::Generic`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Family {
    Python,
    Js,
    Rust,
    C,
    Go,
    Java,
    Swift,
    Generic,
}

/// One lexical scope. Lines are 1-based and inclusive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Scope {
    pub(crate) start_line: u32,
    /// Last signature line, including lines beyond the syntax color cache.
    pub(crate) header_end_line: u32,
    pub(crate) end_line: u32,
    pub(crate) label: String,
    /// Raw header lines beginning at [`Self::start_line`], for syntax color.
    pub(crate) header_lines: Vec<String>,
}

/// Which file a pinned name was taken from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeaderSide {
    /// A plain file, not a diff.
    File,
    /// The Before side of a diff.
    Before,
    /// The After side of a diff.
    After,
}

/// A scope whose definition has scrolled above the viewport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StickyHeader {
    /// Text on the pin, including the definition's leading spaces or tabs.
    pub(crate) label: String,
    /// Same text with that indent removed.
    pub(crate) name: String,
    /// Definition line. Clicking the pin scrolls here when that line is rendered.
    pub(crate) target_line: u32,
    /// Last line of the scope, inclusive.
    /// Last signature line, including lines beyond the syntax color cache.
    pub(crate) header_end_line: u32,
    pub(crate) end_line: u32,
    pub(crate) side: HeaderSide,
    /// Raw header lines beginning at `target_line`, for syntax color.
    pub(crate) header_lines: Vec<String>,
}

/// One rendered diff row. `None` means that side has no source line on the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RenderedLine {
    pub(crate) old: Option<u32>,
    pub(crate) new: Option<u32>,
}

/// Scopes cached for the open file or for both sides of a diff.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SideScopes {
    pub(crate) file: Vec<Scope>,
    pub(crate) old: Vec<Scope>,
    pub(crate) new: Vec<Scope>,
}

/// Family for a repository path, from the file extension.
pub(crate) fn family_for_path(path: &str) -> Family {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let Some((_, ext)) = name.rsplit_once('.') else {
        return Family::Generic;
    };
    match ext.to_ascii_lowercase().as_str() {
        "py" | "pyi" => Family::Python,
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" => Family::Js,
        "rs" => Family::Rust,
        "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => Family::C,
        "go" => Family::Go,
        "java" | "kt" | "kts" | "scala" | "cs" => Family::Java,
        "swift" => Family::Swift,
        _ => Family::Generic,
    }
}

/// Scopes in `source`. A line over a few kilobytes is skipped. `None` means the
/// scan was cancelled.
pub(crate) fn scan_scopes_with(
    source: &str,
    family: Family,
    cancel: &AtomicBool,
) -> Option<Vec<Scope>> {
    if source.is_empty() {
        return Some(Vec::new());
    }
    let mut scopes = scan::scan_family(source, family, cancel)?;
    scopes.retain(|scope| {
        !scope.label.trim().is_empty()
            && scope.start_line >= 1
            && scope.end_line >= scope.start_line
    });
    scopes.sort_by(|left, right| {
        left.start_line
            .cmp(&right.start_line)
            .then(left.end_line.cmp(&right.end_line))
    });
    Some(scopes)
}

/// Scopes in `source`.
#[cfg(test)]
pub(crate) fn scan_scopes(source: &str, family: Family) -> Vec<Scope> {
    scan_scopes_with(source, family, &AtomicBool::new(false)).unwrap_or_default()
}

/// Scopes in one repository file. `None` means the scan was cancelled.
pub(crate) fn scan_file_with(path: &str, source: &str, cancel: &AtomicBool) -> Option<Vec<Scope>> {
    scan_scopes_with(source, family_for_path(path), cancel)
}

/// Innermost scopes whose definition is above `first_visible_line` and that
/// still contain that line. At most [`MAX_STICKY_SCOPES`], outer to inner.
pub(crate) fn sticky_headers(scopes: &[Scope], first_visible_line: u32) -> Vec<StickyHeader> {
    let mut active: Vec<&Scope> = scopes
        .iter()
        .filter(|scope| {
            scope.start_line < first_visible_line && scope.end_line >= first_visible_line
        })
        .collect();
    active.sort_by(|left, right| {
        left.start_line
            .cmp(&right.start_line)
            .then(right.end_line.cmp(&left.end_line))
    });
    if active.len() > MAX_STICKY_SCOPES {
        let drop_count = active.len() - MAX_STICKY_SCOPES;
        active.drain(0..drop_count);
    }
    active
        .into_iter()
        .map(|scope| StickyHeader {
            name: scope.label.trim().to_owned(),
            label: scope.label.clone(),
            target_line: scope.start_line,
            header_end_line: scope.header_end_line.min(scope.end_line),
            end_line: scope.end_line,
            side: HeaderSide::File,
            header_lines: scope.header_lines.clone(),
        })
        .collect()
}

/// Pins for one diff row. Context and added rows use the review file.
/// A deleted row uses the base file. The other side is not appended.
pub(crate) fn diff_sticky_headers(
    old_scopes: &[Scope],
    new_scopes: &[Scope],
    old_line: Option<u32>,
    new_line: Option<u32>,
) -> Vec<StickyHeader> {
    let take = |scopes: &[Scope], line: u32, side: HeaderSide| {
        sticky_headers(scopes, line)
            .into_iter()
            .map(|mut header| {
                header.side = side;
                header
            })
            .collect::<Vec<_>>()
    };
    match (old_line, new_line) {
        (_, Some(new_no)) => take(new_scopes, new_no, HeaderSide::After),
        (Some(old_no), None) => take(old_scopes, old_no, HeaderSide::Before),
        (None, None) => Vec::new(),
    }
}

/// Source line to reveal. The definition wins when that line is on the page.
/// Otherwise the first rendered line that still belongs to the scope.
pub(crate) fn scroll_target_line(header: &StickyHeader, rendered: &[RenderedLine]) -> Option<u32> {
    let mut best: Option<u32> = None;
    let mut saw_definition = false;
    for row in rendered {
        let Some(value) = (match header.side {
            HeaderSide::Before => row.old,
            HeaderSide::After | HeaderSide::File => row.new,
        }) else {
            continue;
        };
        if value == header.target_line {
            saw_definition = true;
        }
        if value >= header.target_line
            && value <= header.end_line
            && best.is_none_or(|best| value < best)
        {
            best = Some(value);
        }
    }
    if saw_definition {
        Some(header.target_line)
    } else {
        best
    }
}

#[cfg(test)]
mod tests {
    use super::Family;
    use super::HeaderSide;
    use super::RenderedLine;
    use super::Scope;
    use super::diff_sticky_headers;
    use super::family_for_path;
    use super::scan_scopes;
    use super::scroll_target_line;
    use super::sticky_headers;

    fn line_of(source: &str, snippet: &str) -> u32 {
        let Some(index) = source.split('\n').position(|line| line.contains(snippet)) else {
            panic!("snippet not found: {snippet}");
        };
        u32::try_from(index + 1).expect("line number fits in u32")
    }

    fn scope_named<'a>(scopes: &'a [Scope], snippet: &str) -> &'a Scope {
        scopes
            .iter()
            .find(|scope| scope.label.contains(snippet))
            .unwrap_or_else(|| panic!("scope not found: {snippet}"))
    }

    fn scope(start: u32, end: u32, label: &str) -> Scope {
        Scope {
            start_line: start,
            header_end_line: start,
            end_line: end,
            label: label.to_owned(),
            header_lines: Vec::new(),
        }
    }

    #[test]
    fn keeps_only_the_innermost_three_scopes() {
        let scopes = vec![
            scope(1, 100, "a"),
            scope(2, 90, "b"),
            scope(3, 80, "c"),
            scope(4, 70, "d"),
            scope(5, 60, "e"),
        ];
        let headers = sticky_headers(&scopes, 10);
        assert_eq!(
            headers
                .iter()
                .map(|header| header.name.as_str())
                .collect::<Vec<_>>(),
            vec!["c", "d", "e"]
        );
        assert_eq!(
            headers
                .iter()
                .map(|header| header.target_line)
                .collect::<Vec<_>>(),
            vec![3, 4, 5]
        );
    }

    #[test]
    fn a_visible_definition_is_not_pinned() {
        let scopes = vec![scope(10, 30, "fn visible")];
        assert_eq!(sticky_headers(&scopes, 10), []);
        let pinned = sticky_headers(&scopes, 11);
        assert_eq!(
            pinned
                .iter()
                .map(|header| header.target_line)
                .collect::<Vec<_>>(),
            vec![10]
        );
    }

    #[test]
    fn long_rust_signature_keeps_the_method_pinned_inside_its_impl() {
        let source = "impl super::ReviewApp {
    fn paint_center_column(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        scroll: Option<super::ScrollRequest>,
        pulse: f32,
        open_path: Option<&str>,
        cmds: &mut Vec<Cmd>,
    ) -> (Option<super::IdentHit>, Option<String>) {
        draw(scroll);
    }
}";
        let scopes = scan_scopes(source, Family::Rust);
        let headers = sticky_headers(&scopes, line_of(source, "draw(scroll)"));
        assert_eq!(
            headers
                .iter()
                .map(|header| header.target_line)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        assert!(headers[1].name.starts_with("fn paint_center_column("));
        assert!(headers[1].name.ends_with('…'));
    }

    #[test]
    fn diff_pins_a_rust_function_with_twelve_parameter_lines() {
        let source = "pub(super) fn paint_diff_scopes(
    ui: &mut Ui,
    layout: &ViewerLayout,
    offset: Option<Vec2>,
    viewport: Option<Rect>,
    body: DiffBody<'_>,
    old_scopes: &[Scope],
    new_scopes: &[Scope],
    gutter_extra: f32,
    colors: PinColors<'_>,
    avoid: Option<Rect>,
    split: Option<SplitPins>,
    cmds: &mut Vec<Cmd>,
) -> PinStack {
    paint_headers()
}
fn next() {}";
        let scopes = scan_scopes(source, Family::Rust);
        let pins = |line| diff_sticky_headers(&[], &scopes, None, Some(line_of(source, line)));
        let headers = pins("paint_headers()");
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[0].target_line, 1);
        assert_eq!(headers[0].header_end_line, line_of(source, ") -> PinStack"));
        assert!(
            headers[0]
                .name
                .starts_with("pub(super) fn paint_diff_scopes(")
        );
        assert_eq!(pins("fn next"), []);
    }

    #[test]
    fn rust_lifetimes_stay_inside_the_signature() {
        let source = [
            "fn parse(&mut self, input: &'a str) {",
            "    let n = 1;",
            "}",
            "fn fmt(&self, f: &mut Formatter<'_>) {",
            "    let n = 2;",
            "}",
            "pub fn new(s: &'a str) {",
            "    let n = 3;",
            "}",
        ]
        .join("\n");
        let scopes = scan_scopes(&source, Family::Rust);
        assert_eq!(
            scopes
                .iter()
                .map(|scope| scope.label.trim())
                .collect::<Vec<_>>(),
            vec![
                "fn parse(&mut self, input: &'a str)",
                "fn fmt(&self, f: &mut Formatter<'_>)",
                "pub fn new(s: &'a str)",
            ]
        );
        let headers = sticky_headers(&scopes, line_of(&source, "let n = 1"));
        assert_eq!(
            headers
                .iter()
                .map(|header| header.name.as_str())
                .collect::<Vec<_>>(),
            vec!["fn parse(&mut self, input: &'a str)"]
        );
        assert_eq!(headers[0].target_line, 1);
    }

    #[test]
    fn else_if_and_catch_are_not_scopes() {
        let source = [
            "function f() {",
            "  if (a) {",
            "    return 1;",
            "  } else if (b) {",
            "    return 2;",
            "  }",
            "}",
            "function g() {",
            "  try {",
            "    return 1;",
            "  } catch (e) {",
            "    return 3;",
            "  }",
            "}",
        ]
        .join("\n");
        let at_else = sticky_headers(
            scan_scopes(&source, Family::Js).as_slice(),
            line_of(&source, "return 2"),
        );
        assert_eq!(
            at_else
                .iter()
                .map(|header| header.name.as_str())
                .collect::<Vec<_>>(),
            vec!["function f()"]
        );
        let at_catch = sticky_headers(
            scan_scopes(&source, Family::Js).as_slice(),
            line_of(&source, "return 3"),
        );
        assert_eq!(
            at_catch
                .iter()
                .map(|header| header.name.as_str())
                .collect::<Vec<_>>(),
            vec!["function g()"]
        );
    }

    #[test]
    fn a_previous_statement_is_not_swallowed() {
        let kotlin = ["val x = 1", "fun go() {", "  val n = 1", "}"].join("\n");
        let kotlin_headers = sticky_headers(
            scan_scopes(&kotlin, Family::Java).as_slice(),
            line_of(&kotlin, "val n"),
        );
        assert_eq!(kotlin_headers.len(), 1);
        assert_eq!(kotlin_headers[0].name, "fun go()");
        assert!(!kotlin_headers[0].name.contains("val x"));
        assert_eq!(kotlin_headers[0].target_line, line_of(&kotlin, "fun go()"));

        let js = ["const a = x()", "function bar() {", "  return 1;", "}"].join("\n");
        let js_headers = sticky_headers(
            scan_scopes(&js, Family::Js).as_slice(),
            line_of(&js, "return 1"),
        );
        assert_eq!(js_headers.len(), 1);
        assert_eq!(js_headers[0].name, "function bar()");
        assert_eq!(js_headers[0].target_line, line_of(&js, "function bar()"));

        let access = [
            "class Box {",
            "public:",
            "void f() {",
            "  int n = 1;",
            "}",
            "};",
        ]
        .join("\n");
        let access_headers = sticky_headers(
            scan_scopes(&access, Family::C).as_slice(),
            line_of(&access, "int n"),
        );
        assert_eq!(
            access_headers
                .iter()
                .map(|header| header.name.as_str())
                .collect::<Vec<_>>(),
            vec!["class Box", "void f()"]
        );
        assert_eq!(access_headers[1].target_line, line_of(&access, "void f()"));

        let macro_src = ["BEGIN_NS", "void f() {", "  int n = 1;", "}"].join("\n");
        let macro_headers = sticky_headers(
            scan_scopes(&macro_src, Family::C).as_slice(),
            line_of(&macro_src, "int n"),
        );
        assert_eq!(macro_headers.len(), 1);
        assert_eq!(macro_headers[0].name, "void f()");
        assert_eq!(
            macro_headers[0].target_line,
            line_of(&macro_src, "void f()")
        );

        let rust = ["#[attr]", "fn parse(&self) {", "    let n = 1;", "}"].join("\n");
        let rust_headers = sticky_headers(
            scan_scopes(&rust, Family::Rust).as_slice(),
            line_of(&rust, "let n"),
        );
        assert_eq!(rust_headers[0].target_line, line_of(&rust, "fn parse"));
        assert!(rust_headers[0].name.contains("fn parse"));
    }

    #[test]
    fn a_very_long_minified_line_bails_out() {
        let line = format!("function x(){{{}{}", "a".repeat(160 * 1024), "}");
        let started = std::time::Instant::now();
        let scopes = scan_scopes(&line, Family::Js);
        assert!(started.elapsed() < std::time::Duration::from_millis(500));
        assert_eq!(scopes, []);
    }

    #[test]
    fn click_target_is_the_definition_when_that_line_is_rendered() {
        let header = sticky_headers(&[scope(1, 20, "void draw()")], 8)
            .into_iter()
            .next()
            .expect("pinned");
        let header = super::StickyHeader {
            side: HeaderSide::After,
            ..header
        };
        let rendered = [
            RenderedLine {
                old: Some(10),
                new: Some(14),
            },
            RenderedLine {
                old: Some(11),
                new: Some(15),
            },
        ];
        assert_eq!(scroll_target_line(&header, &rendered), Some(14));
        let with_def = [
            RenderedLine {
                old: Some(1),
                new: Some(1),
            },
            RenderedLine {
                old: Some(10),
                new: Some(14),
            },
        ];
        assert_eq!(scroll_target_line(&header, &with_def), Some(1));
    }

    #[test]
    fn diff_pins_the_scope_even_when_the_definition_is_outside_the_hunk() {
        let old = [scope(1, 40, "void old_fn()")];
        let new = [scope(4, 40, "void draw()")];
        let headers = diff_sticky_headers(&old, &new, Some(8), Some(12));
        let draw = headers
            .iter()
            .find(|header| header.name == "void draw()")
            .expect("draw");
        assert_eq!(draw.target_line, 4);
        assert_eq!(draw.side, HeaderSide::After);
    }

    #[test]
    fn a_deletion_uses_the_old_file() {
        let old = [scope(1, 20, "void old_fn()")];
        let new = [scope(1, 20, "void new_fn()")];
        let headers = diff_sticky_headers(&old, &new, Some(10), None);
        assert_eq!(
            headers
                .iter()
                .map(|header| header.name.as_str())
                .collect::<Vec<_>>(),
            vec!["void old_fn()"]
        );
        assert_eq!(headers[0].side, HeaderSide::Before);
    }

    #[test]
    fn hunk_markers_are_not_scopes() {
        let source = "@@ -12,3 +12,4 @@\n{\n    let n = 1;\n}\n";
        let scopes = scan_scopes(source, Family::Rust);
        assert!(scopes.iter().all(|scope| !scope.label.contains("@@")));
        assert_eq!(scopes, []);
        let marked = "+fn added() {\n+    let n = 1;\n+}\n";
        assert_eq!(scan_scopes(marked, Family::Rust), []);
    }

    #[test]
    fn cpp_namespace_class_and_function_pin_the_inner_three() {
        let source = [
            "namespace company {",
            "namespace product {",
            "class Widget {",
            "    void draw() {",
            "        const char *s = \"{ }\";",
            "        const char *raw = R\"(})\";",
            "        /* } */",
            "        int n = 1;",
            "    }",
            "};",
            "}",
            "}",
        ]
        .join("\n");
        let scopes = scan_scopes(&source, Family::C);
        let draw = scope_named(&scopes, "void draw");
        assert_eq!(draw.start_line, line_of(&source, "void draw"));
        let headers = sticky_headers(&scopes, line_of(&source, "int n = 1"));
        assert_eq!(
            headers
                .iter()
                .map(|header| header.name.as_str())
                .collect::<Vec<_>>(),
            vec!["namespace product", "class Widget", "void draw()"]
        );
        assert_eq!(headers[2].label, "    void draw()");
        assert_eq!(headers[2].target_line, line_of(&source, "void draw"));
        assert!(
            !headers
                .iter()
                .map(|header| header.name.as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .contains("company")
        );
    }

    #[test]
    fn rust_impl_and_method_ignore_braces_in_strings() {
        let source = [
            "impl Trait for Type",
            "{",
            "    fn method(&self) {",
            "        let s = \"}\";",
            "        // }",
            "        let raw = r#\"}\"#;",
            "        let x = 1;",
            "    }",
            "}",
        ]
        .join("\n");
        let scopes = scan_scopes(&source, Family::Rust);
        let method = scope_named(&scopes, "fn method");
        assert_eq!(method.start_line, line_of(&source, "fn method"));
        assert_eq!(method.end_line, line_of(&source, "let x = 1") + 1);
        let headers = sticky_headers(&scopes, line_of(&source, "let x = 1"));
        assert_eq!(
            headers
                .iter()
                .map(|header| header.name.as_str())
                .collect::<Vec<_>>(),
            vec!["impl Trait for Type", "fn method(&self)"]
        );
        assert_eq!(headers[1].label, "    fn method(&self)");
        assert_eq!(headers[1].target_line, line_of(&source, "fn method"));
    }

    #[test]
    fn a_pinned_header_keeps_a_tab_indent() {
        let source = "impl Type {\n\tfn method(&self) {\n\t\tlet x = 1;\n\t}\n}\n";
        let headers = sticky_headers(
            &scan_scopes(source, Family::Rust),
            line_of(source, "let x = 1"),
        );
        let method = headers
            .iter()
            .find(|header| header.name.contains("fn method"))
            .expect("method");
        assert_eq!(method.label, "\tfn method(&self)");
    }

    #[test]
    fn an_escaped_newline_in_a_string_keeps_later_scopes() {
        let source = "fn a() {\n let s = \"\\\nx\";\n let n = 1;\n}\nfn b() {\n let m = 2;\n}";
        let scopes = scan_scopes(source, Family::Rust);
        let a = scope_named(&scopes, "fn a");
        let b = scope_named(&scopes, "fn b");
        assert_eq!(a.start_line, 1);
        assert_eq!(a.end_line, 5);
        assert_eq!(b.start_line, 6);
        assert_eq!(b.end_line, 8);
    }

    #[test]
    fn object_literal_lines_return_quickly() {
        let line = format!("{{ id: 1, v: \"{}\" }},", "x".repeat(6_000));
        let source = (0..300)
            .map(|_| line.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let started = std::time::Instant::now();
        let scopes = scan_scopes(&source, Family::Js);
        assert!(
            started.elapsed() < std::time::Duration::from_millis(500),
            "object-literal scan took {:?}",
            started.elapsed()
        );
        assert!(
            scopes.iter().all(|scope| !scope.label.contains("id:")),
            "data lines must not become pins, got {scopes:?}"
        );
    }

    #[test]
    fn a_changed_row_uses_only_the_after_side() {
        let old = [scope(1, 40, "fn draw(&self)")];
        let changed = [scope(1, 40, "fn draw(&self, scale: f32)")];
        let headers = diff_sticky_headers(&old, &changed, Some(10), Some(10));
        assert_eq!(
            headers
                .iter()
                .map(|header| header.name.as_str())
                .collect::<Vec<_>>(),
            vec!["fn draw(&self, scale: f32)"]
        );
        assert!(
            headers
                .iter()
                .all(|header| header.side == HeaderSide::After)
        );

        let old_class = [scope(1, 80, "class Foo"), scope(2, 40, "def m(self):")];
        let new_class = [scope(1, 80, "class Bar"), scope(2, 40, "def m(self):")];
        let renamed = diff_sticky_headers(&old_class, &new_class, Some(10), Some(10));
        assert_eq!(
            renamed
                .iter()
                .map(|header| header.name.as_str())
                .collect::<Vec<_>>(),
            vec!["class Bar", "def m(self):"]
        );
        assert!(
            renamed
                .iter()
                .all(|header| header.side == HeaderSide::After)
        );
    }

    #[test]
    fn a_black_style_signature_includes_the_body() {
        let source = "def foo(\n a,\n b,\n):\n x = 1\n";
        let scopes = scan_scopes(source, Family::Python);
        let foo = scope_named(&scopes, "def foo");
        assert_eq!(foo.start_line, 1);
        assert!(
            foo.end_line >= line_of(source, "x = 1"),
            "body was dropped, scope ends at {}",
            foo.end_line
        );
    }

    #[test]
    fn where_clauses_and_parameter_defaults_are_scopes() {
        let rust = [
            "fn prev() {",
            "    let n = 1;",
            "}",
            "fn foo<T>(x: T) -> T",
            "where",
            " T: Clone,",
            "{",
            "    let n = 2;",
            "}",
            "impl<T> Foo for Bar<T>",
            "where",
            "    T: Clone",
            "{",
            "    fn m(&self) {}",
            "}",
        ]
        .join("\n");
        let scopes = scan_scopes(&rust, Family::Rust);
        let prev = scope_named(&scopes, "fn prev");
        let foo = scope_named(&scopes, "fn foo");
        assert!(foo.label.contains("where"), "label was {}", foo.label);
        assert!(!foo.label.contains("fn prev"));
        assert!(prev.end_line < foo.start_line);
        assert_eq!(foo.start_line, line_of(&rust, "fn foo"));
        assert!(foo.end_line >= line_of(&rust, "let n = 2"));
        let impl_scope = scope_named(&scopes, "impl<T> Foo for Bar<T>");
        assert!(impl_scope.label.contains("where"));
        assert!(impl_scope.end_line >= line_of(&rust, "fn m"));

        let js = "function f(\n a = 1,\n b = 2\n) {\n  return 1;\n}\n";
        let js_scopes = scan_scopes(js, Family::Js);
        let function = scope_named(&js_scopes, "function f");
        assert!(function.label.contains("function f"));
        assert!(function.end_line >= line_of(js, "return 1"));
    }

    #[test]
    fn a_struct_literal_does_not_pin_the_enclosing_function_twice() {
        let source = "\
pub(in crate::ui) fn file_session(
    root: PathBuf,
    source: &str,
) -> crate::ui::Session {
    crate::ui::Session {
        review_branch: String::new(),
    }
}
";
        let scopes = scan_scopes(source, Family::Rust);
        let line = line_of(source, "review_branch");
        let headers = sticky_headers(&scopes, line);
        let pins: Vec<_> = headers
            .iter()
            .filter(|header| header.label.contains("file_session"))
            .collect();
        assert_eq!(pins.len(), 1, "active pins: {headers:?}");
        assert!(
            !pins[0].label.contains("review_branch"),
            "the struct literal was folded into the pin: {}",
            pins[0].label
        );
        let fixtures = std::fs::read_to_string("src/ui/fixtures.rs").expect("fixtures");
        let fixtures_scopes = scan_scopes(&fixtures, Family::Rust);
        let body = line_of(&fixtures, "review_branch: String::new()");
        let fixtures_pins = sticky_headers(&fixtures_scopes, body);
        assert_eq!(
            fixtures_pins
                .iter()
                .filter(|header| header.label.contains("file_session"))
                .count(),
            1,
            "fixtures.rs still pins file_session twice: {fixtures_pins:?}"
        );
    }

    #[test]
    fn swift_pins_protocol_extension_and_actor() {
        let source = "\
protocol Drawer {\n    func draw()\n}\nextension Box {\n    func extra() {}\n}\nactor Room {\n    func enter() {}\n}\n";
        assert_eq!(family_for_path("Sources/Room.swift"), Family::Swift);
        let scopes = scan_scopes(source, Family::Swift);
        let labels: Vec<_> = scopes.iter().map(|scope| scope.label.as_str()).collect();
        assert!(
            labels.iter().any(|label| label.contains("protocol Drawer")),
            "{labels:?}"
        );
        assert!(
            labels.iter().any(|label| label.contains("extension Box")),
            "{labels:?}"
        );
        assert!(
            labels.iter().any(|label| label.contains("actor Room")),
            "{labels:?}"
        );
    }

    #[test]
    fn swift_strings_keep_later_functions_in_place() {
        let source = "\
func load() {\n    let s = \"hello \\(foo(\"{\"))\"\n    func inner() {\n        return 1\n    }\n}\nfunc after() {}\n";
        let scopes = scan_scopes(source, Family::Swift);
        let load = scope_named(&scopes, "func load");
        let after_line = line_of(source, "func after");
        assert!(
            load.end_line < after_line,
            "interpolation moved load: {load:?}"
        );
        let inner = scope_named(&scopes, "func inner");
        assert!(inner.end_line <= load.end_line, "{inner:?} {load:?}");
        let raw = "\
func raw() {\n    let s = #\"a\" { b\"#\n    func inner() {}\n}\nfunc after() {}\n";
        let raw_scopes = scan_scopes(raw, Family::Swift);
        let raw_fn = scope_named(&raw_scopes, "func raw");
        assert!(
            raw_fn.end_line < line_of(raw, "func after"),
            "raw string moved raw: {raw_fn:?}"
        );
    }

    #[test]
    fn one_long_line_does_not_drop_later_scopes() {
        let long = "x".repeat(9_000);
        let source = format!("{long}\nfn kept() {{\n    let n = 1;\n}}\n");
        let scopes = scan_scopes(&source, Family::Rust);
        let kept = scope_named(&scopes, "fn kept");
        assert_eq!(kept.start_line, line_of(&source, "fn kept"));
        assert!(kept.end_line >= line_of(&source, "let n = 1"));
    }
}
