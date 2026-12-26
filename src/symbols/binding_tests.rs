//! Regression cases distilled from `SnapKit`, Click, mitt and Nano ID.
use super::{
    CallEdgeKind, ReferenceAccess, ReferenceLookup, Symbol, SymbolIndex, index_repo_cached,
    sites_for_edge,
};
use crate::test_support::TempDir;

fn hit<'a>(index: &'a SymbolIndex, path: &str, line: u32, name: &str, column: u32) -> &'a Symbol {
    index
        .resolve_at_byte(name, path, line, column)
        .filter(|r| r.unique)
        .unwrap_or_else(|| panic!("missing unique target for {name} at {path}:{line}:{column}"))
        .best
}

#[test]
fn argument_labels_do_not_read_the_callers_variable() {
    for (path, source) in [
        ("a.py", "def run(item):\n    take(item=item)\n"),
        (
            "a.swift",
            "func run(item: Int) {\n    take(item: item)\n}\n",
        ),
    ] {
        let dir = TempDir::with_files("labels", &[(path, source)]);
        let index = index_repo_cached(&dir, None);
        let label = 9;
        let value = u32::try_from(source.lines().nth(1).unwrap().rfind("item").unwrap()).unwrap();
        let target = hit(&index, path, 2, "item", value);
        assert_eq!(target.start_line, 1);
        let refs = index.references_for_address(&target.address).unwrap();
        assert_eq!(refs.sites.len(), 1, "{path} {refs:?}");
        assert_eq!(refs.sites[0].start, crate::idx(value));
        assert!(
            index.resolve_at_byte("item", path, 2, label).is_none(),
            "{path}"
        );
        assert!(
            matches!(
                index.references_at(
                    "item",
                    path,
                    Some(2),
                    Some(label),
                    index.role_at(path, 2, label)
                ),
                ReferenceLookup::Missing
            ),
            "{path}"
        );
    }
}

#[test]
fn swift_assigned_field_is_a_write_but_the_receiver_and_value_are_reads() {
    let source = "class Box {\nvar target: Int = 0\nfunc set(box: Box, target: Int) {\nbox.target = target\nself.target = target\n}\n}";
    let dir = TempDir::with_files("swift-write", &[("a.swift", source)]);
    let index = index_repo_cached(&dir, None);
    for (name, column, line, access, count) in [
        ("target", 4, 2, ReferenceAccess::Write, 2),
        ("box", 0, 3, ReferenceAccess::Read, 1),
        ("target", 13, 3, ReferenceAccess::Read, 2),
    ] {
        let target = hit(&index, "a.swift", 4, name, column);
        assert_eq!(target.start_line, line);
        let refs = index.references_for_address(&target.address).unwrap();
        assert_eq!(refs.sites.len(), count, "{refs:?}");
        assert!(
            refs.sites.iter().all(|site| site.access == access),
            "{refs:?}"
        );
    }
}

#[test]
fn swift_guard_shadows_after_initialization_except_in_the_failure_branch() {
    let source = "func run(item: Int?) {\nguard let item = item,\nlet other = get(item),\nother == item else {\nprint(item)\nreturn\n}\nprint(other, item)\n}";
    let dir = TempDir::with_files("guard", &[("a.swift", source)]);
    let index = index_repo_cached(&dir, None);
    for (name, line, col, expected, uses) in [
        ("item", 2, 17, 1, &[2, 5][..]),
        ("item", 5, 6, 1, &[2, 5]),
        ("item", 3, 16, 2, &[3, 4, 8]),
        ("item", 4, 9, 2, &[3, 4, 8]),
        ("item", 8, 13, 2, &[3, 4, 8]),
        ("other", 4, 0, 3, &[4, 8]),
    ] {
        let target = hit(&index, "a.swift", line, name, col);
        assert_eq!(target.start_line, expected, "{name} at {line}:{col}");
        let refs = index.references_for_address(&target.address).unwrap();
        assert_eq!(
            refs.sites.iter().map(|r| r.line).collect::<Vec<_>>(),
            uses,
            "{name}"
        );
    }
}

#[test]
fn generic_type_parameters_shadow_unrelated_types_only_inside_their_declarations() {
    let source = "type MapOf<Events> = Events;\ninterface Emitter<Events> {\non<Key extends keyof Events>(event: Key): Events;\n}\nfunction read<Events>(x: Events): Events { return x; }\nconst outside: Events = {};\n";
    for path in ["a.ts", "a.tsx"] {
        let dir = TempDir::with_files(
            "type-params",
            &[
                (path, source),
                (
                    "fixture.ts",
                    "export type Events = {};\nconst value: Key = 0;",
                ),
            ],
        );
        let index = index_repo_cached(&dir, None);
        for (name, line, expected, uses) in [
            ("Events", 1, 1, 1),
            ("Events", 3, 2, 2),
            ("Key", 3, 3, 1),
            ("Events", 5, 5, 2),
        ] {
            let col = source
                .lines()
                .nth(crate::idx(line - 1))
                .unwrap()
                .rfind(name)
                .unwrap();
            let target = hit(&index, path, line, name, u32::try_from(col).unwrap());
            assert_eq!(
                (&*target.path, target.start_line),
                (path, expected),
                "{target:?}"
            );
            let refs = index.references_for_address(&target.address).unwrap();
            assert_eq!(refs.sites.len(), uses, "{target:?}");
            assert!(
                refs.sites
                    .iter()
                    .all(|site| site.access == ReferenceAccess::Type)
            );
        }
        assert_eq!(hit(&index, path, 6, "Events", 15).path, "fixture.ts");
        assert!(index.resolve_at_byte("Key", "fixture.ts", 2, 13).is_none());
    }
}

#[test]
fn script_callback_arguments_are_located_value_edges_unless_shadowed() {
    let source = "function random() {}\nfunction custom() {\nmake(1, random);\nmake(2, random);\n}\nfunction local(random) { make(3, random); }";
    for path in ["a.js", "a.ts", "a.tsx"] {
        let dir = TempDir::with_files("callback", &[(path, source)]);
        let index = index_repo_cached(&dir, None);
        let callback = index.symbol_at(path, 1, "random").unwrap();
        let caller = index.symbol_at(path, 2, "custom").unwrap();
        let refs = index.references_for_address(&callback.address).unwrap();
        assert_eq!(refs.sites.len(), 2);
        assert!(
            refs.sites
                .iter()
                .all(|s| s.access == ReferenceAccess::Value),
            "{path} {refs:?}"
        );
        let graph = crate::graph::diagram(&index.call_path_for(&callback.address), &index);
        assert!(graph.edges.iter().any(|e| e.from == caller.address
            && e.to == callback.address
            && e.kind == CallEdgeKind::Value));
        assert_eq!(
            sites_for_edge(&index, &caller.address, &callback.address).len(),
            2
        );
        let shadow = hit(&index, path, 6, "random", 33);
        assert_eq!(shadow.start_line, 6);
        assert_eq!(
            index.references_for_address(&shadow.address).unwrap().sites[0].access,
            ReferenceAccess::Read
        );
    }
}

#[test]
fn generic_parameters_do_not_steal_value_names() {
    let source = "function random() {}\nfunction read<random>(x: random) {\nuse(random);\n}\n";
    let dir = TempDir::with_files("type-value", &[("a.ts", source)]);
    let index = index_repo_cached(&dir, None);
    assert_eq!(hit(&index, "a.ts", 2, "random", 25).start_line, 2);
    let callee = hit(&index, "a.ts", 3, "random", 4);
    assert_eq!(callee.start_line, 1);
    assert_eq!(
        index.references_for_address(&callee.address).unwrap().sites[0].access,
        ReferenceAccess::Value
    );
}

#[test]
fn swift_guard_tuple_bindings_survive_closure_compaction_and_stop_at_the_block() {
    let src = "func f() {\nif ready {\nguard let (x, y) = pair else { return }\nxs.map { _ in x + y }\n}\nuse(x)\n}\n";
    let dir = TempDir::with_files("guard-tuple", &[("a.swift", src)]);
    let index = index_repo_cached(&dir, None);
    for (name, col) in [("x", 14), ("y", 18)] {
        let target = hit(&index, "a.swift", 4, name, col);
        assert_eq!(target.start_line, 3);
        assert_eq!(
            index
                .references_for_address(&target.address)
                .unwrap()
                .sites
                .len(),
            1
        );
    }
    assert!(index.resolve_at_byte("x", "a.swift", 6, 4).is_none());
}

#[test]
fn python_union_annotation_has_inverse_type_site() {
    let dir = TempDir::with_files(
        "annotation",
        &[
            ("core.py", "class Context: pass\n"),
            (
                "types.py",
                "from core import Context\ndef run(ctx: Context | None = None): pass\n",
            ),
        ],
    );
    let index = index_repo_cached(&dir, None);
    let class = hit(&index, "types.py", 2, "Context", 13);
    assert_eq!(class.path, "core.py");
    assert!(
        index
            .references_for_address(&class.address)
            .unwrap()
            .sites
            .iter()
            .any(|s| s.path == "types.py" && s.line == 2 && s.access == ReferenceAccess::Type)
    );
}

#[test]
fn python_local_annotation_precedes_unrelated_class() {
    let dir = TempDir::with_files(
        "aliases",
        &[
            ("a.py", "Alias = int\ndef f(x: Alias | None): pass\n"),
            ("other.py", "class Alias: pass\n"),
        ],
    );
    let index = index_repo_cached(&dir, None);
    let alias = hit(&index, "a.py", 2, "Alias", 9);
    assert_eq!(alias.path, "a.py");
    assert!(
        index
            .references_for_address(&alias.address)
            .unwrap()
            .sites
            .iter()
            .any(|s| s.line == 2 && s.access == ReferenceAccess::Type)
    );
}

#[test]
fn java_candidates_exclude_other_owners_and_arities() {
    let dir = TempDir::with_files(
        "ties",
        &[(
            "A.java",
            "class A {\nvoid f(String s){\nf(1); }\nvoid f(int n){}\nvoid f(){} }\nclass Other {void f(){} }",
        )],
    );
    let index = index_repo_cached(&dir, None);
    let call = index.resolve_at_byte("f", "A.java", 3, 0).unwrap();
    assert!(!call.unique);
    let mut lines = vec![call.best.start_line];
    lines.extend(call.alternatives.iter().map(|s| s.start_line));
    lines.sort_unstable();
    assert_eq!(lines, [2, 4]);
}
