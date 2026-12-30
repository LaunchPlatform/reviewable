use super::*;
use crate::cli::{StartupAction, parse_startup_args};
use crate::test_support::{TempDir, git};

#[test]
fn architecture_requires_exactly_two_revisions_and_an_optional_format() {
    assert!(matches!(
        parse_startup_args(["--architecture", "old", "new", "--json"]),
        StartupAction::Architecture {
            format: ReportFormat::Json,
            ..
        }
    ));
    for args in [
        vec!["--architecture", "old"],
        vec!["--architecture", "old", "new", "--other"],
        vec!["--architecture", "--help", "new"],
    ] {
        assert!(matches!(
            parse_startup_args(args),
            StartupAction::InvalidArg(_)
        ));
    }
    assert!(matches!(
        parse_startup_args(["--", "--architecture"]),
        StartupAction::LaunchGui { .. }
    ));
}

fn commit(dir: &Path) {
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", "snapshot"]);
}

#[test]
fn compares_committed_calls_across_a_move_and_a_visibility_change() {
    let dir = TempDir::with_files(
        "architecture",
        &[
            ("src/lib.rs", "mod app; mod view;"),
            (
                "src/app/mod.rs",
                "pub fn read_selection(input: usize) -> usize { crate::view::extract_text(input + 42) }",
            ),
            (
                "src/view/mod.rs",
                "pub fn extract_text(input: usize) -> usize { input }\nfn menu() { crate::app::read_selection(1); }",
            ),
        ],
    );
    git(&dir, &["init", "-q"]);
    commit(&dir);
    dir.write(
        "src/app/mod.rs",
        "pub fn open_find() { crate::view::read_selection(2); }",
    );
    dir.write("src/view/mod.rs","fn extract_text(input: usize) -> usize { input }\nfn menu() { read_selection(1); }\npub fn read_selection(input: usize) -> usize { extract_text(input + 42) }");
    commit(&dir);
    dir.write("src/view/mod.rs", "");
    let report = compare(&dir, "HEAD^", "HEAD").unwrap();
    let index = |name: &str| {
        report
            .nodes
            .iter()
            .position(|n| n.after.as_ref().is_some_and(|s| s.name == name))
            .unwrap()
    };
    let reader = index("read_selection");
    let helper = index("extract_text");
    assert_eq!(
        report.nodes[reader].before.as_ref().unwrap().path,
        "src/app/mod.rs"
    );
    assert_eq!(
        report.nodes[helper]
            .before
            .as_ref()
            .unwrap()
            .visibility
            .as_deref(),
        Some("pub")
    );
    assert_eq!(
        report.nodes[helper]
            .after
            .as_ref()
            .unwrap()
            .visibility
            .as_deref(),
        Some("private")
    );
    assert!(report.retained.contains(&(reader, helper)));
    assert!(report.retained.contains(&(index("menu"), reader)));
    assert_eq!(report.added, [(index("open_find"), reader)]);
    assert_eq!(report.removed, []);
    assert_eq!(report.before.cyclic_groups.len(), 1);
    assert_eq!(report.after.cyclic_groups.len(), 0);
    assert_eq!(
        (report.before.cross_directory, report.after.cross_directory),
        (2, 1)
    );
    assert_eq!(compare(&dir, "HEAD", "HEAD").unwrap().nodes.len(), 0);
    assert!(compare(&dir, "no-such-ref", "HEAD").is_err());
}

#[test]
fn ambiguous_moves_are_not_paired_by_line_order() {
    let function = |path: &str| Function {
        def: Definition {
            path: path.to_owned(),
            line: 1,
            name: "render".into(),
            owner: None,
            visibility: None,
        },
        body: "draw(canvas, x, y, width, height)".into(),
    };
    assert_eq!(
        matching::pair(&[function("a"), function("b")], &[function("c")]),
        [None]
    );
}

#[test]
fn report_data_cannot_close_the_json_element() {
    let attack = "</script><script>alert(1)</script>";
    let page = html(&serde_json::to_string(attack).unwrap());
    assert!(!page.contains(attack));
    assert!(page.contains("\\u003c/script>"));
}

#[test]
fn renamed_function_keeps_callers_but_duplicate_new_bodies_do_not_claim_it() {
    let function = |name: &str| Function {
        def: Definition {
            path: "a.rs".into(),
            line: 10,
            name: name.into(),
            owner: None,
            visibility: None,
        },
        body: "{ let area = width * height; calculate(area, scale, border) }".into(),
    };
    let old = [function("compute")];
    assert_eq!(matching::pair(&old, &[function("measure")]), [Some(0)]);
    assert_eq!(
        matching::pair(&old, &[function("measure"), function("layout")]),
        [None, None]
    );
}

#[test]
fn skipped_blobs_are_disclosed_even_without_tree_truncation() {
    let dir = TempDir::with_files("partial-report", &[("lib.rs", "pub fn kept() {}")]);
    git(&dir, &["init", "-q"]);
    commit(&dir);
    dir.write("lib.rs", "pub fn kept() {} /*\r*/");
    commit(&dir);
    let report = compare(&dir, "HEAD^", "HEAD").unwrap();
    assert_eq!(report.before.files_skipped, 0);
    assert_eq!(report.after.files_skipped, 1);
    assert!(!report.after.truncated);
}
