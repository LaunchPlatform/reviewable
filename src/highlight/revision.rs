//! A single exact replacement describes even scattered changes. Bound the
//! changed envelope before asking Tree-sitter to reparse an edited copy.
use tree_sitter::{InputEdit, Point, Tree};

fn point(text: &str) -> Point {
    Point::new(
        text.matches('\n').count(),
        text.rfind('\n').map_or(text.len(), |i| text.len() - i - 1),
    )
}

fn edit(before: &str, after: &str) -> Option<InputEdit> {
    let limit = before.len().min(after.len()) / 4;
    if before.len().abs_diff(after.len()) > limit {
        return None;
    }
    let mut start = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(start) || !after.is_char_boundary(start) {
        start -= 1;
    }
    let mut suffix = before[start..]
        .bytes()
        .rev()
        .zip(after[start..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(before.len() - suffix)
        || !after.is_char_boundary(after.len() - suffix)
    {
        suffix -= 1;
    }
    let old = before.len() - suffix;
    let new = after.len() - suffix;
    if old.max(new) - start > limit {
        return None;
    }
    Some(InputEdit {
        start_byte: start,
        old_end_byte: old,
        new_end_byte: new,
        start_position: point(&before[..start]),
        old_end_position: point(&before[..old]),
        new_end_position: point(&after[..new]),
    })
}

pub(super) fn seed(before: &str, after: &str, tree: impl FnOnce() -> Option<Tree>) -> Option<Tree> {
    if before.len().min(after.len()) < 32 * 1024 {
        return None;
    }
    let change = edit(before, after)?;
    let mut copy = tree()?;
    if copy.root_node().has_error() {
        return None;
    }
    copy.edit(&change);
    Some(copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::highlight_tree;
    use std::time::Instant;
    fn examples(base: &str) -> [(&'static str, String, bool); 7] {
        let middle = base.len() / 2;
        let mut scattered = base.to_owned();
        for i in [middle, middle + 500, middle + 1000].into_iter().rev() {
            let index = base[..i].rfind("work").unwrap();
            scattered.replace_range(index..index + 4, "task");
        }
        [
            ("line", base.replacen("café", "cafë", 1), true),
            ("scattered", scattered, true),
            ("insert", format!("// 🦀\r\n{base}"), true),
            ("delete", base[..base.len() / 4].into(), false),
            ("rename", base.into(), true),
            ("rewrite", "const X:u8=3;\n".repeat(base.len() / 14), false),
            (
                "boundary",
                base.replacen("} // note */", "} /* open", 1),
                true,
            ),
        ]
    }

    fn compare(size: usize, samples: usize) {
        let line = "pub fn work() { let café = 3; } // note */\n";
        let base = line.repeat(size / line.len());
        let lang = reviewable_model::for_highlight(std::path::Path::new("a.rs")).unwrap();
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&lang.grammar()).unwrap();
        let tree = parser.parse(&base, None).unwrap();
        let id = tree.root_node().id();
        for (label, after, expected) in examples(&base) {
            let mut warm = Vec::new();
            let mut cold = Vec::new();
            for _ in 0..samples {
                let start = Instant::now();
                let old = seed(&base, &after, || Some(tree.clone()));
                assert_eq!(old.is_some(), expected, "{label}");
                let reused = parser.parse(&after, old.as_ref()).unwrap();
                warm.push(start.elapsed());
                let start = Instant::now();
                let full = parser.parse(&after, None).unwrap();
                cold.push(start.elapsed());
                assert_eq!(
                    highlight_tree(lang, &after, &reused),
                    highlight_tree(lang, &after, &full),
                    "{label}"
                );
                assert_eq!(tree.root_node().id(), id);
                assert_eq!(tree.root_node().end_byte(), base.len());
            }
            warm.sort();
            cold.sort();
            println!(
                "{label} parse median {:?} independent {:?} reuse {expected}",
                warm[samples / 2],
                cold[samples / 2]
            );
        }
    }

    #[test]
    fn revision_colors_match_independent_rust_parse() {
        compare(36_000, 1);
    }

    #[test]
    #[ignore = "release revision benchmark"]
    fn rust_revision_latency() {
        compare(500_000, 5);
    }
}

/// Run once per process with and without `REVIEWABLE_BENCH_REUSE`. Retain both
/// trees and compare process peak RSS, including the temporary edited tree.
#[test]
#[ignore = "release revision peak memory benchmark"]
fn rust_revision_memory() {
    let line = "pub fn work() { let café = 3; } // note */\n";
    let base = line.repeat(500_000 / line.len());
    let after = base.replacen("work", "task", 1);
    let lang = reviewable_model::for_highlight(std::path::Path::new("a.rs")).unwrap();
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&lang.grammar()).unwrap();
    let first = parser.parse(&base, None).unwrap();
    let old = std::env::var_os("REVIEWABLE_BENCH_REUSE")
        .and_then(|_| seed(&base, &after, || Some(first.clone())));
    let second = parser.parse(&after, old.as_ref()).unwrap();
    std::hint::black_box((first, second));
}

#[test]
fn changed_comment_boundary_matches_full_in_both_directions() {
    use crate::git::review::Retention::Session;
    use crate::highlight::Blob;
    use std::sync::atomic::AtomicBool;
    let plain = format!(
        "// start\nfn affected() {{}}\n// */\n{}",
        "fn other() {}\n".repeat(3000)
    );
    let comment = plain.replacen("//", "/*", 1);
    for (head, base) in [(&plain, &comment), (&comment, &plain)] {
        let source = Blob::new("x.rs", head.clone(), Session);
        let target = Blob::new("x.rs", base.clone(), Session);
        let actual = target
            .paint("x.rs", &AtomicBool::default(), None, Some(&source))
            .unwrap();
        assert_eq!(
            *actual,
            crate::highlight::highlight_source("x.rs", base).unwrap()
        );
        assert_ne!(actual.lines[1], source.colors("x.rs").unwrap().lines[1]);
    }
}
