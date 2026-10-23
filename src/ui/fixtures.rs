//! Fixture data shared by the stories and the UI tests. Compiled for tests and
//! the `storybook` feature only. Tests use some of them, so the rest are unused
//! in a test build without the feature.
#![cfg_attr(not(feature = "storybook"), allow(dead_code))]

use crate::diff::ParsedDiff;
use crate::git::ChangedFile;
use crate::git::FileStat;
use crate::shell::ViewKind;
use crate::shell::ViewSnapshot;
use crate::worktree::TreeNode;

/// One hunk with `regions` added lines, each after a kept line. Every added
/// line is its own hunk mark.
pub(in crate::ui) fn regions_diff(regions: usize) -> ParsedDiff {
    let mut diff = format!("@@ -1,{} +1,{} @@\n", regions * 2, regions * 3);
    for region in 1..=regions {
        diff.push_str(" kept\n");
        diff.push_str(&format!("+region {region}\n"));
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
            let index = match node.children.iter().position(|child| child.rel == rel) {
                Some(index) => index,
                None => {
                    node.children.push(TreeNode {
                        name: (*part).to_owned(),
                        rel,
                        is_dir,
                        children: Vec::new(),
                    });
                    node.children.len() - 1
                }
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
        dir.push_str(&format!("/level_{level}"));
        paths.push(format!("{dir}/mod_{level}.rs"));
    }
    paths
}
