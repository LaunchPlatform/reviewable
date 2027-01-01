//! Offline comparison of GitHub review coordinates with local three-line diffs.
use super::Ranges;
use crate::{diff::parse_unified, git};
use std::{collections::BTreeMap, path::Path};

fn parse(patch: &str) -> Ranges {
    Ranges::from_patch(&parse_unified(patch).lines)
}

#[test]
fn matching_hunk_bounds_can_map_context_differently() {
    let a = parse("@@ -1,3 +1,2 @@\n top\n-same\n same");
    let b = parse("@@ -1,3 +1,2 @@\n top\n same\n-same");
    assert_eq!(a.before_hunks, b.before_hunks);
    assert_eq!(a.after_hunks, b.after_hunks);
    assert_ne!(a.context, b.context);
}

#[test]
#[ignore = "requires pinned PR fixtures and local Git objects, see docs/github.md"]
fn review_range_parity() {
    let dir = std::env::var("REVIEWABLE_RANGE_FIXTURES").unwrap();
    let mut fixtures = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "ids"))
        .collect::<Vec<_>>();
    assert!(!fixtures.is_empty(), "expected at least one .ids file");
    fixtures.sort();
    for fixture in fixtures {
        compare(&fixture);
    }
}

fn compare(fixture: &Path) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ids = std::fs::read_to_string(fixture).unwrap();
    let ids: Vec<_> = ids.split_whitespace().collect();
    let &[base, head] = ids.as_slice() else {
        panic!("expected base and head")
    };
    for id in [base, head] {
        gix::ObjectId::from_hex(id.as_bytes()).unwrap();
    }
    let before = git::merge_base_commit(root, base, head).unwrap();
    let files = git::review::changed_files(
        root,
        &before,
        head,
        &std::sync::atomic::AtomicBool::default(),
    )
    .unwrap();
    let json = std::fs::read(fixture.with_extension("json")).unwrap();
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&json).unwrap();
    let mut remote = BTreeMap::new();
    for row in &rows {
        let path = row["filename"].as_str().unwrap();
        assert!(remote.insert(path, row["patch"].as_str()).is_none());
    }

    let (mut missing, mut local_only, mut bounds, mut context, mut matched) = (0, 0, 0, 0, 0);
    for file in &files {
        let Some(patch) = remote.remove(file.path.as_str()) else {
            local_only += 1;
            continue;
        };
        let Some(patch) = patch else {
            missing += 1;
            continue;
        };
        let diff = git::file_diff_with_context(
            root,
            &before,
            head,
            file.diff_paths(),
            git::DiffRange::TwoDot,
            3,
        )
        .unwrap();
        let local = parse(&diff.text);
        let github = parse(patch);
        let same_bounds =
            local.before_hunks == github.before_hunks && local.after_hunks == github.after_hunks;
        let same_context = local.context == github.context;
        if same_bounds && same_context {
            matched += 1;
        } else {
            bounds += usize::from(!same_bounds);
            context += usize::from(!same_context);
            eprintln!(
                "  {} bounds_match={same_bounds} context_match={same_context}",
                file.path
            );
        }
    }
    eprintln!(
        "{} github={} matched={matched} bounds_differ={bounds} context_differ={context} omitted={missing} local_only={local_only} github_only={}",
        fixture.display(),
        rows.len(),
        remote.len()
    );
}
