//! Snapshot identity, including project inputs outside the parsed files.

use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use reviewable_model::Cache;

use super::IndexOutcome;
use super::IndexStage;
use super::index_cached;
use crate::test_support::TempDir;
use crate::test_support::git;

fn commit(dir: &TempDir, root: &str) -> String {
    dir.write("Cargo.toml", &format!("[lib]\npath = \"{root}.rs\"\n"));
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", root]);
    crate::git::commit_id(dir, "HEAD").unwrap()
}

#[test]
fn warm_file_cache_rebinds_calls_and_recomputes_manifest_only_changes() {
    let temp = TempDir::with_files(
        "pinned-tree",
        &[
            ("first.rs", "pub mod child;\r\nfn from_first() {}\r\n"),
            ("second.rs", "pub mod child;\r\nfn from_second() {}\r\n"),
            (
                "child.rs",
                "pub(in crate::child) fn target() {}\r\nfn caller() { target(); }\r\n",
            ),
        ],
    );
    git(&temp, &["init", "-q"]);
    git(&temp, &["config", "core.autocrlf", "false"]);
    let first = commit(&temp, "first");
    let second = commit(&temp, "second");
    temp.write("Cargo.toml", "[lib]\npath = \"local.rs\"\n");
    temp.write("child.rs", "fn dirty() {}\n");
    let cache_dir = TempDir::new("snapshot-cache");
    let cache = Cache::open(cache_dir.to_path_buf());
    let cancel = AtomicBool::new(false);
    for (oid, expected) in [
        (&first, "first.rs"),
        (&second, "second.rs"),
        (&first, "first.rs"),
    ] {
        let IndexOutcome::Ready(index) =
            index_cached(&temp, Some(oid), Some(&cache), &cancel, |_| {}).unwrap()
        else {
            panic!("snapshot cancelled");
        };
        let root = index
            .linked_symbol("child.rs", Some(1), Some(7))
            .expect("crate keyword");
        assert_eq!(root.path, expected);
        let find = |name| index.symbols.iter().find(|s| s.name == name).unwrap();
        let target = &find("target").address;
        let caller = &find("caller").address;
        let prefix = format!("reviewable://commit/{oid}/child.rs#");
        assert!(target.starts_with(&prefix));
        let raw = "pub(in crate::child) fn target() {}\r\nfn caller() { target(); }\r\n";
        assert!(caller.ends_with(&format!("@b{}", raw.find("caller").unwrap())));
        let hash = if oid.len() == 64 {
            reviewable_model::ObjectHash::Sha256
        } else {
            reviewable_model::ObjectHash::Sha1
        };
        assert_eq!(
            index.source_blob_id("child.rs").unwrap(),
            reviewable_model::blob_id(raw.as_bytes(), hash)
        );
        let sites = super::sites_for_edge(&index, caller, target);
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].line, 2);
        assert!(sites[0].address.starts_with(&prefix));
        let refs = index.references_for_address(target).unwrap();
        assert_eq!(refs.sites[0].line, 2);
        assert_eq!(refs.sites[0].preview, "fn caller() { target(); }");
        assert!(!index.symbols.iter().any(|s| s.name == "dirty"));
    }
}

#[test]
fn invalid_or_cancelled_commit_never_becomes_the_worktree() {
    let temp = TempDir::with_files("pinned-cancel", &[("first.rs", "fn local() {}")]);
    git(&temp, &["init", "-q"]);
    let oid = commit(&temp, "first");
    let cancel = AtomicBool::new(false);
    assert!(index_cached(&temp, Some("HEAD"), None, &cancel, |_| {}).is_err());
    let outcome = index_cached(&temp, Some(&oid), None, &cancel, |progress| {
        if progress.stage == IndexStage::Indexing {
            cancel.store(true, Ordering::Relaxed);
        }
    })
    .unwrap();
    assert!(matches!(outcome, IndexOutcome::Cancelled));
}

#[test]
fn empty_tree_has_no_sources_even_with_a_populated_checkout() {
    let temp = TempDir::with_files("empty-index", &[("local.rs", "fn local() {}")]);
    git(&temp, &["init", "-q"]);
    let cancel = AtomicBool::new(false);
    for oid in [crate::git::EMPTY_TREE_SHA1, crate::git::EMPTY_TREE_SHA256] {
        let IndexOutcome::Ready(index) =
            index_cached(&temp, Some(oid), None, &cancel, |_| {}).unwrap()
        else {
            panic!("empty tree cancelled");
        };
        assert_eq!(index.files_indexed, 0);
        assert_eq!(index.symbols.len(), 0);
    }
}

#[test]
#[ignore = "release benchmark, see docs/performance.md"]
fn perf_comparison_index() {
    use crate::test_support::measure;

    let dir = TempDir::new("comparison-index");
    git(&dir, &["init", "-q"]);
    for i in 0..50 {
        dir.write(
            &format!("src/item_{i}.rs"),
            &format!("pub fn item_{i}() {{}}\n"),
        );
    }
    let base = commit(&dir, "src/item_0");
    dir.write("src/item_49.rs", "pub fn changed() {}\n");
    let head = commit(&dir, "src/item_0");
    let cancel = AtomicBool::new(false);
    let pair = |cache: &Cache| {
        let mut shared = super::index_files::SharedFiles::new();
        [&head, &base].map(|oid| {
            let IndexOutcome::Ready(index) =
                super::index_shared(&dir, Some(oid), Some(cache), &mut shared, &cancel, |_| {})
                    .unwrap()
            else {
                panic!("benchmark cancelled");
            };
            index
        })
    };
    let check = |[head, base]: &[Box<super::SymbolIndex>; 2]| {
        assert_eq!(head.files_indexed, 50);
        assert_eq!(base.files_indexed, 50);
        assert!(head.symbols.iter().any(|s| s.name == "changed"));
        assert!(base.symbols.iter().any(|s| s.name == "item_49"));
        assert_eq!(
            head.files
                .iter()
                .zip(&base.files)
                .filter(|(a, b)| std::sync::Arc::ptr_eq(a, b))
                .count(),
            49
        );
    };
    let archives = TempDir::new("comparison-cache");
    let mut pass = 0;
    measure(
        "cold_comparison_50",
        || {
            pass += 1;
            pair(&Cache::open(archives.join(pass.to_string())))
        },
        check,
    );
    let cache = Cache::open(archives.join(pass.to_string()));
    for index in pair(&cache) {
        for file in &index.files {
            assert!(
                cache
                    .load_blob(&file.grammar, &file.blob_id)
                    .unwrap()
                    .is_some()
            );
        }
    }
    measure("warm_comparison_50", || pair(&cache), check);
}

#[test]
fn cache_maintenance_preserves_both_sides_after_publication() {
    let dir = TempDir::with_files("budgeted-pair", &[("a.rs", "fn first() {}\n")]);
    git(&dir, &["init", "-q"]);
    dir.write("shared.rs", "fn shared() {}\n");
    let first = commit(&dir, "a");
    dir.write("a.rs", "fn second() {}\n");
    let second = commit(&dir, "a");
    let archives = TempDir::new("budgeted-cache");
    let cancel = AtomicBool::new(false);
    let mut batch = super::IndexBatch {
        root: &dir,
        cancel: &cancel,
        cache: Some(Cache::open(archives.to_path_buf())),
        budget: Some(0),
        protected: Vec::new(),
        shared: super::index_files::SharedFiles::new(),
    };
    let indexes = [first, second].map(|oid| {
        let IndexOutcome::Ready(index) = batch.build(Some(&oid), |_| {}).unwrap() else {
            panic!("snapshot cancelled");
        };
        index
    });
    let [left, right] = &indexes;
    assert!(std::sync::Arc::ptr_eq(&left.files[1], &right.files[1]));
    let ids = indexes.map(|index| index.source_blob_id("a.rs").unwrap().to_owned());
    assert_ne!(ids[0], ids[1]);
    batch.finish();
    let cache = Cache::open(archives.to_path_buf());
    for id in ids {
        assert!(cache.load_blob("rust", &id).unwrap().is_some());
    }
}

/// Companion to the small UI fixture. Run this in a clone with #80's history.
#[test]
#[ignore = "requires the original review commit in the local object database"]
fn open_kind_on_original_review_commit() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let oid = "bceb62f24ce1b05ca0c6e5f80a56370a48601246";
    let cancel = AtomicBool::new(false);
    let IndexOutcome::Ready(index) = index_cached(root, Some(oid), None, &cancel, |_| {}).unwrap()
    else {
        panic!("review indexing cancelled")
    };
    let symbol = index
        .symbol_at("src/ui/mod.rs", 242, "OpenKind")
        .expect("enum");
    let refs = index.references_for_address(&symbol.address).unwrap();
    for (path, lines) in [
        ("src/ui/app/jobs.rs", &[595, 642, 1792][..]),
        ("src/ui/app/session.rs", &[584, 596, 686, 791, 803][..]),
    ] {
        for &line in lines {
            let site = refs
                .sites
                .iter()
                .find(|site| site.path == path && site.line == line)
                .unwrap_or_else(|| panic!("missing {path}:{line}"));
            let selected: String = index
                .line_text(path, line)
                .unwrap()
                .chars()
                .skip(site.start)
                .take(site.end - site.start)
                .collect();
            assert_eq!(selected, "OpenKind");
        }
    }
}

#[test]
#[ignore = "requires PR #398 in the local object database"]
fn explain_target_symbol_on_original_review_commit() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let oid = "3b6513851a764b4a3e46391c900972422aec8c99";
    let cancel = AtomicBool::new(false);
    let IndexOutcome::Ready(index) = index_cached(root, Some(oid), None, &cancel, |_| {}).unwrap()
    else {
        panic!("review indexing cancelled")
    };
    let super::ReferenceLookup::Ready(list) = index.references_at(
        "SYMBOL",
        "src/analysis/interaction.rs",
        Some(17),
        Some(21),
        super::NameRole::Value,
    ) else {
        panic!("expected references for ExplainTarget::SYMBOL");
    };
    assert_eq!(
        list.visible_sites(super::TestVisibility::ProductionOnly)
            .map(|(_, site)| (site.path.as_str(), site.line))
            .collect::<Vec<_>>(),
        [
            ("src/analysis/interaction.rs", 200),
            ("src/ui/hover_toolbar.rs", 739),
            ("src/ui/stories/hover_toolbar.rs", 230),
        ]
    );
    assert_eq!(list.sites.len(), 8);
    assert!(
        list.sites
            .iter()
            .all(|site| site.access == super::ReferenceAccess::Read)
    );
}
