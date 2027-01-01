//! Fixture data shared by the stories and the UI tests. Compiled for tests and
//! the `storybook` feature only. Tests use some of them, so the rest are unused
//! in a test build without the feature.
#![cfg_attr(
    not(feature = "storybook"),
    allow(dead_code, reason = "some fixtures are used only by storybook stories")
)]

use std::fmt::Write as _;

#[cfg(test)]
use crate::diff::ParsedDiff;
use crate::git::ChangedFile;
use crate::git::CommitSummary;
use crate::git::FileStat;
use crate::shell::ViewKind;
use crate::shell::ViewSnapshot;
use crate::symbols::CallPath;
use crate::symbols::CallSite;
use crate::symbols::Symbol;
use crate::symbols::SymbolIndex;
use crate::ui::CursorInfo;
use crate::ui::call_path::CallPathView;
use crate::worktree::TreeNode;

/// One hunk with `regions` added lines, each after a kept line. Every added
/// line is its own hunk mark.
#[cfg(test)]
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
        requested_head: "feature/tabs".to_owned(),
        requested_base: "main".to_owned(),
        ..ViewSnapshot::blank()
    }
}

fn changed(status: &str, path: &str, old_path: Option<&str>, stat: FileStat) -> ChangedFile {
    ChangedFile {
        hunk_count: 1,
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

/// Sample commit history for Commits and Sidebar stories, ordered newest first.
pub(in crate::ui) fn commits() -> Vec<CommitSummary> {
    vec![
        CommitSummary {
            oid: "e4f1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3".to_owned(),
            short_oid: "e4f1a2b".to_owned(),
            subject: "Add Git commits view to the left sidebar with two-commit diff".to_owned(),
            author: "Ada Lovelace".to_owned(),
            time_secs: 1_797_107_158,
            parents: vec!["d3e0f1a2b3c4d5e6f708192a3b4c5d6e7f8091a2".to_owned()],
            branches: vec!["feature/commits".to_owned()],
        },
        CommitSummary {
            oid: "d3e0f1a2b3c4d5e6f708192a3b4c5d6e7f8091a2".to_owned(),
            short_oid: "d3e0f1a".to_owned(),
            subject: "Expose commit log and two-dot compare in gitoxide backend".to_owned(),
            author: "Grace Hopper".to_owned(),
            time_secs: 1_797_020_758,
            parents: vec!["c2d9e0f1a2b3c4d5e6f708192a3b4c5d6e7f8091".to_owned()],
            branches: Vec::new(),
        },
        CommitSummary {
            oid: "c2d9e0f1a2b3c4d5e6f708192a3b4c5d6e7f8091".to_owned(),
            short_oid: "c2d9e0f".to_owned(),
            subject: "Merge branch 'main' into feature/commits".to_owned(),
            author: "Linus".to_owned(),
            time_secs: 1_796_934_358,
            parents: vec![
                "b1c8d9e0f1a2b3c4d5e6f708192a3b4c5d6e7f80".to_owned(),
                "90a7b8c9d0e1f2a3b4c5d6e7f8091a2b3c4d5e6f".to_owned(),
            ],
            branches: vec!["main".to_owned()],
        },
        CommitSummary {
            oid: "b1c8d9e0f1a2b3c4d5e6f708192a3b4c5d6e7f80".to_owned(),
            short_oid: "b1c8d9e".to_owned(),
            subject: "Compact long paths in the changed-file sidebar".to_owned(),
            author: "Ada Lovelace".to_owned(),
            time_secs: 1_796_847_958,
            parents: vec!["a0b7c8d9e0f1a2b3c4d5e6f708192a3b4c5d6e7f".to_owned()],
            branches: Vec::new(),
        },
        CommitSummary {
            oid: "a0b7c8d9e0f1a2b3c4d5e6f708192a3b4c5d6e7f".to_owned(),
            short_oid: "a0b7c8d".to_owned(),
            subject: "Initial commit".to_owned(),
            author: "Linus".to_owned(),
            time_secs: 1_796_761_558,
            parents: Vec::new(),
            branches: Vec::new(),
        },
    ]
}

#[cfg(test)]
/// A session with `path` open as a plain file of `source`, on an indexed tree.
pub(in crate::ui) fn file_session(
    root: std::path::PathBuf,
    index: SymbolIndex,
    path: &str,
    source: &str,
) -> crate::ui::RepositorySession {
    crate::ui::RepositorySession {
        root,
        branches: Vec::new(),
        remote_tips: Vec::new(),
        branch_stats: std::collections::HashMap::new(),
        checked_out_branch: None,
        default_branch: String::new(),
        review_branch: String::new(),
        base_branch: String::new(),
        requested_head: String::new(),
        requested_base: String::new(),
        head_oid: String::new(),
        base_oid: String::new(),
        branch_head_oid: None,
        branch_merge_base_oid: None,
        three_dot: false,
        compare_note: String::new(),
        changes: std::sync::Arc::default(),
        catalog: std::sync::Arc::default(),
        history: crate::ui::CommitHistory::default(),
        tree: tree(&[]),
        tree_truncated: false,
        index: std::sync::Arc::new(index),
        syntax_index: None,
        before_index: None,
        suspended_revision: None,
        index_ready: true,
        trust: crate::analysis::TrustChoice::Syntax,
        swift_package: crate::ui::trust::SwiftPackage::Absent,
        swift_build_description: crate::ui::trust::SwiftBuildDescription::Absent,
        center: crate::ui::SourceDocument::file(
            path.to_owned(),
            source.lines().map(str::to_owned).collect::<Vec<String>>(),
            crate::ui::FileExtent::Full,
        ),
        inspections: crate::ui::inspection::InspectionPanes::default(),
        highlights: None,
        scope_cache: None,
        highlight_line: None,
        highlight_side: None,
        scroll_line: None,
        scroll_row: None,
        scroll_policy: crate::ui::ScrollPolicy::IfOffscreen,
        scroll_motion: crate::ui::ScrollMotion::Ease,
        scroll_name: String::new(),
        land_name: String::new(),
    }
}

#[cfg(test)]
/// A pending comment on lines `start..=end` of `path`, not yet submitted.
pub(in crate::ui) fn note(
    path: &str,
    start: u32,
    end: u32,
    body: &str,
) -> crate::shell::ReviewComment {
    crate::shell::ReviewComment {
        path: path.to_owned(),
        start_line: start,
        end_line: end,
        body: body.to_owned(),
        markdown: None,
        subject: if end == 0 {
            crate::shell::CommentSubject::File
        } else {
            crate::shell::CommentSubject::Lines
        },
        github_body: None,
        author: "You".into(),
        time: None,
        resolved: false,
        can_toggle: false,
        delete_id: None,
        edit_id: None,
        last_edited_at: None,
        github_thread_id: String::new(),
        database_id: None,
        root_comment_index: None,
        submitted: false,
        address: format!("reviewable://worktree/{path}#L{start}-{end}"),
        source_side: crate::diff::SourceSide::After,
    }
}

pub(in crate::ui) fn sidebar_hit(line: u32, text: &str) -> crate::search::SearchMatch {
    let (prefix, _) = text.split_once("SidebarTab").expect("sidebar tab fixture");
    let start = prefix.chars().count();
    crate::search::SearchMatch::from_line(line, text, start, start + "SidebarTab".len())
}

/// Sample project-wide search results grouped across multiple files.
pub(in crate::ui) fn search_results() -> crate::search::ProjectSearchResults {
    use crate::search::FileSearchResults;
    use crate::search::ProjectSearchResults;

    let files = vec![
        FileSearchResults {
            path: "src/ui/sidebar.rs".to_owned(),
            matches: vec![
                crate::ui::fixtures::sidebar_hit(19, "pub(in crate::ui) enum SidebarTab {"),
                crate::ui::fixtures::sidebar_hit(
                    70,
                    "    ui.selectable_value(&mut tab, SidebarTab::Files, \"Files\");",
                ),
                crate::ui::fixtures::sidebar_hit(
                    71,
                    "    ui.selectable_value(&mut tab, SidebarTab::Search, \"Search\");",
                ),
            ],
        },
        FileSearchResults {
            path: "src/ui/app/mod.rs".to_owned(),
            matches: vec![crate::ui::fixtures::sidebar_hit(
                43,
                "            sidebar_tab: SidebarTab::Git,",
            )],
        },
        FileSearchResults {
            path: "src/ui/app/commands.rs".to_owned(),
            matches: vec![crate::ui::fixtures::sidebar_hit(
                104,
                "                if tab == crate::ui::sidebar::SidebarTab::Search {",
            )],
        },
    ];
    let total_matches = files.iter().map(|file| file.matches.len()).sum();
    ProjectSearchResults {
        files,
        total_matches,
        files_scanned: 42,
        truncated: false,
    }
}
