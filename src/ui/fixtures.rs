//! Fixture data shared by the stories and the UI tests. Compiled for tests and
//! the `storybook` feature only. Tests use some of them, so the rest are unused
//! in a test build without the feature.
#![cfg_attr(
    not(feature = "storybook"),
    allow(dead_code, reason = "some fixtures are used only by storybook stories")
)]

use std::fmt::Write as _;

use crate::diff::ParsedDiff;
use crate::git::ChangedFile;
use crate::git::FileStat;
use crate::shell::ViewKind;
use crate::shell::ViewSnapshot;
use crate::symbols::CallPath;
use crate::symbols::CallSite;
use crate::symbols::ReferenceKind;
use crate::symbols::ReferenceList;
use crate::symbols::Symbol;
use crate::symbols::SymbolIndex;
use crate::symbols::SymbolReference;
use crate::ui::CursorInfo;
use crate::ui::call_path::CallPathView;
use crate::ui::references::ReferencesView;
use crate::worktree::TreeNode;

/// One hunk with `regions` added lines, each after a kept line. Every added
/// line is its own hunk mark.
pub(in crate::ui) fn regions_diff(regions: usize) -> ParsedDiff {
    let mut diff = format!("@@ -1,{} +1,{} @@\n", regions * 2, regions * 3);
    for region in 1..=regions {
        diff.push_str(" kept\n");
        let _ = writeln!(diff, "+region {region}");
    }
    crate::diff::parse_unified(&diff)
}

/// A tab view on `path`. A `line` of 0 has no place in the file yet.
pub(in crate::ui) fn view(path: &str, kind: ViewKind, line: u32, name: &str) -> ViewSnapshot {
    ViewSnapshot {
        path: path.to_owned(),
        kind,
        line,
        name: name.to_owned(),
        review: "feature/tabs".to_owned(),
        base: "main".to_owned(),
        ..ViewSnapshot::blank()
    }
}

fn changed(status: &str, path: &str, old_path: Option<&str>, stat: FileStat) -> ChangedFile {
    ChangedFile {
        status: status.to_owned(),
        path: path.to_owned(),
        old_path: old_path.map(str::to_owned),
        stat,
    }
}

/// One changed file of each kind the list marks: counts, rename, copy, binary,
/// deletion, and a stat git did not report.
pub(in crate::ui) fn changes() -> Vec<ChangedFile> {
    let lines = |added, removed| FileStat::Lines { added, removed };
    vec![
        changed("M", "src/ui/sidebar.rs", None, lines(84, 31)),
        changed("A", "src/ui/fixtures.rs", None, lines(212, 0)),
        changed("D", "src/ui/old_panel.rs", None, lines(0, 147)),
        changed(
            "R",
            "src/ui/tab_bar.rs",
            Some("src/ui/history_buttons.rs"),
            FileStat::Renamed,
        ),
        changed(
            "C",
            "docs/ui-components.md",
            Some("docs/template.md"),
            FileStat::Copied,
        ),
        changed("M", "assets/icon.png", None, FileStat::Binary),
        changed("T", "scripts/link", None, FileStat::Unknown),
        changed("M", "Cargo.lock", None, lines(1204, 988)),
    ]
}

/// Changed files with deep folder chains and long filenames for narrow-sidebar stories.
pub(in crate::ui) fn long_changes() -> Vec<ChangedFile> {
    let lines = |added, removed| FileStat::Lines { added, removed };
    vec![
        changed("M", "beanhub/models/access_token.py", None, lines(12, 3)),
        changed(
            "M",
            "tests/integration/web/account/test_access_token.py",
            None,
            lines(99, 8),
        ),
        changed(
            "M",
            "beanhub/views/web/account/access_token/routes.py",
            None,
            lines(18, 4),
        ),
        changed(
            "A",
            "migrations/versions/2026-12-02_d6e7f8a9b0c1_hash_access_tokens_and_auth_sessions.py",
            None,
            lines(119, 0),
        ),
        changed(
            "R",
            "src/ui/tab_bar.rs",
            Some("src/ui/history_buttons.rs"),
            FileStat::Renamed,
        ),
    ]
}

/// A working tree with these slash-separated file paths. Folders come first,
/// then names without case, the order `worktree::working_tree` gives.
pub(in crate::ui) fn tree(paths: &[&str]) -> TreeNode {
    let mut root = TreeNode {
        name: "reviewable".to_owned(),
        rel: String::new(),
        is_dir: true,
        children: Vec::new(),
    };
    for path in paths {
        let mut node = &mut root;
        let parts: Vec<&str> = path.split('/').collect();
        for (depth, part) in parts.iter().enumerate() {
            let rel = parts[..=depth].join("/");
            let is_dir = depth + 1 < parts.len();
            let index = if let Some(index) = node.children.iter().position(|child| child.rel == rel)
            {
                index
            } else {
                node.children.push(TreeNode {
                    name: (*part).to_owned(),
                    rel,
                    is_dir,
                    children: Vec::new(),
                });
                node.children.len() - 1
            };
            node = &mut node.children[index];
        }
    }
    sort_tree(&mut root);
    root
}

fn sort_tree(node: &mut TreeNode) {
    node.children.sort_by(|left, right| {
        right
            .is_dir
            .cmp(&left.is_dir)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    node.children.iter_mut().for_each(sort_tree);
}

/// A folder chain `depth` levels deep with a file at each level.
pub(in crate::ui) fn deep_paths(depth: usize) -> Vec<String> {
    let mut paths = Vec::new();
    let mut dir = String::from("crates");
    for level in 1..=depth {
        let _ = write!(dir, "/level_{level}");
        paths.push(format!("{dir}/mod_{level}.rs"));
    }
    paths
}

/// A function symbol in `path` spanning `start..=end`, with a commit address.
pub(in crate::ui) fn symbol(name: &str, path: &str, start: u32, end: u32) -> Symbol {
    Symbol {
        name: name.to_owned(),
        kind: "function".to_owned(),
        path: path.to_owned(),
        start_line: start,
        end_line: end,
        signature_end_line: start,
        signature: format!("fn {name}()"),
        enclosing: None,
        body: String::new(),
        body_start: 0,
        address: format!("reviewable://commit/abc/{path}#sym/fn:{name}@b{start}"),
    }
}

/// A lookup for `query` from `src/lib.rs` that found no definition.
pub(in crate::ui) fn cursor_named(query: &str) -> CursorInfo {
    CursorInfo {
        query: query.to_owned(),
        best: None,
        alternatives: Vec::new(),
        enclosing: None,
        from_file: "src/lib.rs".to_owned(),
        pending_index: false,
    }
}

/// A lookup that resolved to `symbol`.
pub(in crate::ui) fn cursor_symbol(symbol: Symbol) -> CursorInfo {
    CursorInfo {
        query: symbol.name.clone(),
        from_file: symbol.path.clone(),
        best: Some(symbol),
        alternatives: Vec::new(),
        enclosing: None,
        pending_index: false,
    }
}

/// Callers of `target` in `src/symbols.rs`. Each chain lists caller names,
/// outermost last; the diagram adds the target box at the end of each one.
pub(in crate::ui) fn call_path(target: &str, chains: &[&[&str]]) -> CallPath {
    let site = |name: &str, line: u32| CallSite {
        name: name.to_owned(),
        path: "src/symbols.rs".to_owned(),
        line,
        address: format!("reviewable://commit/abc/src/symbols.rs#sym/fn:{name}@b{line}"),
        test: false,
    };
    CallPath {
        target: target.to_owned(),
        address: format!("reviewable://commit/abc/src/symbols.rs#sym/fn:{target}@b1"),
        chains: chains
            .iter()
            .enumerate()
            .map(|(row, names)| {
                let row_u32 = u32::try_from(row).unwrap_or(0);
                names
                    .iter()
                    .enumerate()
                    .map(|(step, name)| {
                        let step_u32 = u32::try_from(step).unwrap_or(0);
                        site(name, 10 + 20 * row_u32 + 4 * step_u32)
                    })
                    .collect()
            })
            .collect(),
        callees: Vec::new(),
        truncated: false,
        definitions: 1,
    }
}

/// [`call_path`] laid out against an empty index, the way the app stores it.
pub(in crate::ui) fn call_path_view(target: &str, chains: &[&[&str]]) -> CallPathView {
    CallPathView::new(call_path(target, chains), &SymbolIndex::default())
}

/// Sample cross-file references for a function, including production and test calls.
pub(in crate::ui) fn function_references_view() -> ReferencesView {
    ReferencesView::new(ReferenceList {
        target: "parse".to_owned(),
        kind: "function".to_owned(),
        address: "reviewable://worktree/src/parser.rs#sym/fn:parse@b1".to_owned(),
        path: "src/parser.rs".to_owned(),
        line: 1,
        is_function: true,
        definitions: 1,
        references: vec![
            SymbolReference {
                path: "src/parser.rs".to_owned(),
                line: 18,
                start_col: 12,
                end_col: 17,
                kind: ReferenceKind::Call,
                enclosing: Some("parse_all".to_owned()),
                test: false,
                line_text: "    let ast = parse(input, true);".to_owned(),
                address: "reviewable://worktree/src/parser.rs#ref=b200..b205".to_owned(),
            },
            SymbolReference {
                path: "src/driver.rs".to_owned(),
                line: 4,
                start_col: 18,
                end_col: 23,
                kind: ReferenceKind::Import,
                enclosing: None,
                test: false,
                line_text: "use crate::parser::parse;".to_owned(),
                address: "reviewable://worktree/src/driver.rs#ref=b40..b45".to_owned(),
            },
            SymbolReference {
                path: "src/driver.rs".to_owned(),
                line: 27,
                start_col: 8,
                end_col: 13,
                kind: ReferenceKind::Call,
                enclosing: Some("compile".to_owned()),
                test: false,
                line_text: "        parse(source, opts.strict)".to_owned(),
                address: "reviewable://worktree/src/driver.rs#ref=b310..b315".to_owned(),
            },
            SymbolReference {
                path: "src/parser.rs".to_owned(),
                line: 42,
                start_col: 14,
                end_col: 19,
                kind: ReferenceKind::Call,
                enclosing: Some("parses_empty_input".to_owned()),
                test: true,
                line_text: "    assert!(parse(\"\", false).is_empty());".to_owned(),
                address: "reviewable://worktree/src/parser.rs#ref=b510..b515".to_owned(),
            },
        ],
    })
}

/// Sample references for a local variable with reads and writes.
pub(in crate::ui) fn variable_references_view() -> ReferencesView {
    ReferencesView::new(ReferenceList {
        target: "total".to_owned(),
        kind: "binding".to_owned(),
        address: "reviewable://worktree/src/calc.rs#sym/var:total@b32".to_owned(),
        path: "src/calc.rs".to_owned(),
        line: 3,
        is_function: false,
        definitions: 1,
        references: vec![
            SymbolReference {
                path: "src/calc.rs".to_owned(),
                line: 5,
                start_col: 8,
                end_col: 13,
                kind: ReferenceKind::Write,
                enclosing: Some("sum_items".to_owned()),
                test: false,
                line_text: "        total += item.amount;".to_owned(),
                address: "reviewable://worktree/src/calc.rs#ref=b70..b75".to_owned(),
            },
            SymbolReference {
                path: "src/calc.rs".to_owned(),
                line: 8,
                start_col: 7,
                end_col: 12,
                kind: ReferenceKind::Read,
                enclosing: Some("sum_items".to_owned()),
                test: false,
                line_text: "    if total > limit {".to_owned(),
                address: "reviewable://worktree/src/calc.rs#ref=b110..b115".to_owned(),
            },
            SymbolReference {
                path: "src/calc.rs".to_owned(),
                line: 11,
                start_col: 4,
                end_col: 9,
                kind: ReferenceKind::Read,
                enclosing: Some("sum_items".to_owned()),
                test: false,
                line_text: "    total".to_owned(),
                address: "reviewable://worktree/src/calc.rs#ref=b145..b150".to_owned(),
            },
        ],
    })
}

/// Three paths into `target`. `main` and `other` both pass through `helper`,
/// so that edge belongs to two paths. `side` reaches `target` on its own edge.
pub(in crate::ui) fn shared_edge_view() -> CallPathView {
    let site = |name: &str, line: u32| CallSite {
        name: name.to_owned(),
        path: "src/lib.rs".to_owned(),
        line,
        address: format!("reviewable://commit/abc/src/lib.rs#sym/fn:{name}@b1"),
        test: false,
    };
    let path = CallPath {
        target: "target".to_owned(),
        address: site("target", 40).address,
        chains: vec![
            vec![site("main", 1), site("helper", 10), site("target", 40)],
            vec![site("other", 20), site("helper", 10), site("target", 40)],
            vec![site("side", 30), site("target", 40)],
        ],
        callees: Vec::new(),
        truncated: false,
        definitions: 1,
    };
    CallPathView::new(path, &SymbolIndex::default())
}

/// An index that holds exactly `symbols`, as if the scan read `files` files.
pub(in crate::ui) fn index(symbols: Vec<Symbol>, files: usize) -> SymbolIndex {
    let mut index = SymbolIndex::default();
    index.symbols = symbols;
    index.files_indexed = files;
    index
}

#[cfg(test)]
/// A session with `path` open as a plain file of `source`, on an indexed tree.
pub(in crate::ui) fn file_session(
    root: std::path::PathBuf,
    index: SymbolIndex,
    path: &str,
    source: &str,
) -> crate::ui::Session {
    crate::ui::Session {
        root,
        branches: Vec::new(),
        default_branch: String::new(),
        review_branch: String::new(),
        base_branch: String::new(),
        review_oid: String::new(),
        base_oid: String::new(),
        three_dot: false,
        compare_note: String::new(),
        changes: Vec::new(),
        tree: tree(&[]),
        tree_truncated: false,
        index,
        index_ready: true,
        trust: crate::analysis::TrustChoice::Syntax,
        center: crate::ui::Center::File {
            path: path.to_owned(),
            lines: source.lines().map(str::to_owned).collect(),
            truncated: false,
        },
        explain: crate::ui::explain::ExplainPanes::default(),
        highlights: None,
        highlight_line: None,
        scroll_line: None,
        scroll_row: None,
        scroll_name: String::new(),
        land_name: String::new(),
    }
}

/// A saved note on lines `start..=end` of `path`, not yet submitted.
pub(in crate::ui) fn note(path: &str, start: u32, end: u32, body: &str) -> crate::shell::Note {
    crate::shell::Note {
        path: path.to_owned(),
        start_line: start,
        end_line: end,
        body: body.to_owned(),
        question: false,
        file_level: false,
        submitted: false,
        address: format!("reviewable://worktree/{path}#L{start}-{end}"),
        side: 0,
        lines: crate::shell::LineOrigin::Review,
    }
}
