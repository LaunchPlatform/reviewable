use std::fs;

use reviewable_model::ObjectHash;

use crate::test_support::TempDir;
use crate::test_support::git;

use super::FileListMark;
use super::FileStat;
use super::compare;
use super::open_repo;

fn temp_git() -> TempDir {
    TempDir::new("git")
}

fn init_repo(dir: &std::path::Path) {
    git(dir, &["init", "-b", "main"]);
    git(dir, &["config", "user.email", "test@example.com"]);
    git(dir, &["config", "user.name", "Test"]);
}

#[test]
fn branch_list_with_master_and_main_selects_master() {
    let branches = vec!["main".to_owned(), "master".to_owned()];
    assert_eq!(super::fallback_default(&branches), "master");
}

#[test]
fn feature_branch_lists_the_changed_file() {
    let temp = temp_git();
    init_repo(&temp);
    fs::create_dir_all(temp.join("src")).unwrap();
    fs::write(temp.join("src/lib.rs"), "fn kept() {}\n").unwrap();
    fs::write(temp.join("notes.txt"), "same\nfn kept() {}\n").unwrap();
    git(&temp, &["add", "src/lib.rs", "notes.txt"]);
    git(&temp, &["commit", "-m", "base"]);
    git(&temp, &["switch", "-c", "feature"]);
    fs::write(
        temp.join("src/lib.rs"),
        "fn kept() {}\nfn added() { kept(); }\n",
    )
    .unwrap();
    git(&temp, &["add", "src/lib.rs"]);
    git(&temp, &["commit", "-m", "add fn"]);

    let repo = open_repo(&temp).unwrap();
    assert_eq!(repo.default_branch, "main");
    assert_eq!(repo.review_branch, "feature");
    let compared = compare(&repo.root, "main", "feature").unwrap();
    assert!(compared.three_dot);
    let lib = compared
        .files
        .iter()
        .find(|file| file.path == "src/lib.rs")
        .unwrap();
    assert_eq!(
        lib.stat,
        FileStat::Lines {
            added: 1,
            removed: 0
        }
    );
    let diff = super::file_diff(&repo.root, "main", "feature", "src/lib.rs", true).unwrap();
    assert!(diff.text.contains("fn added()"), "{}", diff.text);
    assert!(!diff.used_binary);
    let same = super::file_diff(&repo.root, "main", "feature", "notes.txt", true).unwrap();
    assert!(!same.used_binary);
    let parsed = crate::diff::parse_unified(&same.text);
    assert!(parsed.rows.iter().any(|row| {
        row.left_text.as_deref() == Some("fn kept() {}")
            && row.right_text.as_deref() == Some("fn kept() {}")
    }));
    let blob = super::show_blob(&repo.root, "feature", "src/lib.rs").unwrap();
    assert!(blob.contains("fn added()"));
    assert!(super::merge_base_commit(&repo.root, "main", "feature").is_some());
    assert!(super::show_blob(&repo.root, "feature", "missing.rs").is_none());
}

#[test]
fn unrelated_histories_fall_back_to_tip_diff() {
    let temp = temp_git();
    init_repo(&temp);
    fs::write(temp.join("a.txt"), "one\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "main"]);
    git(&temp, &["checkout", "--orphan", "side"]);
    git(&temp, &["read-tree", "--empty"]);
    let _ = fs::remove_file(temp.join("a.txt"));
    fs::write(temp.join("b.txt"), "two\n").unwrap();
    git(&temp, &["add", "b.txt"]);
    git(&temp, &["commit", "-m", "side"]);

    let compared = compare(&temp, "main", "side").unwrap();
    assert!(!compared.three_dot);
    assert!(compared.files.iter().any(|file| file.path == "b.txt"));
}

#[test]
fn open_repo_rejects_a_missing_path() {
    let temp = temp_git();
    assert!(open_repo(&temp.join("missing")).is_err());
}

#[test]
fn git_numstat_counts_text_and_marks_rename_and_binary() {
    let temp = temp_git();
    init_repo(&temp);
    fs::create_dir_all(temp.join("src")).unwrap();
    fs::write(temp.join("src/git.rs"), "a\nb\nc\n").unwrap();
    fs::write(temp.join("old.rs"), "same\n").unwrap();
    fs::write(temp.join("pic.bin"), [0, 1, 2]).unwrap();
    git(&temp, &["add", "."]);
    git(&temp, &["commit", "-m", "base"]);
    git(&temp, &["switch", "-c", "feature"]);
    let rewritten: String = (0..12).map(|index| format!("n{index}\n")).collect();
    fs::write(temp.join("src/git.rs"), rewritten).unwrap();
    git(&temp, &["mv", "old.rs", "new.rs"]);
    fs::write(temp.join("pic.bin"), [0, 255]).unwrap();
    git(&temp, &["add", "."]);
    git(&temp, &["commit", "-m", "change"]);

    let compared = compare(&temp, "main", "feature").unwrap();
    let text = compared
        .files
        .iter()
        .find(|file| file.path == "src/git.rs")
        .unwrap();
    assert_eq!(
        text.stat.list_mark(),
        Some(FileListMark::Counts {
            added: "+12".to_owned(),
            removed: "\u{2212}3".to_owned(),
        })
    );
    let renamed = compared
        .files
        .iter()
        .find(|file| file.path == "new.rs")
        .unwrap();
    assert_eq!(
        renamed.stat.list_mark(),
        Some(FileListMark::Marker("renamed"))
    );
    let binary = compared
        .files
        .iter()
        .find(|file| file.path == "pic.bin")
        .unwrap();
    assert_eq!(binary.stat, FileStat::Binary);
    assert_eq!(
        binary.stat.list_mark(),
        Some(FileListMark::Marker("binary"))
    );
}

#[test]
fn a_nul_in_the_middle_of_a_buffer_is_binary() {
    let mut text = b"pub fn render() {\n".to_vec();
    text.extend_from_slice(b"    let notice = \"Binary files a/a.png and b/a.png differ\";\n");
    text.extend_from_slice(b"    let patch = \"GIT binary patch\";\n");
    for n in 0..600 {
        text.extend(format!("    let line_{n} = {n};\n").into_bytes());
    }
    text.extend_from_slice(b"}\n");
    let mut changed = text.clone();
    changed.extend_from_slice(b"pub fn extra() {}\n");
    assert!(matches!(
        super::oxide::lines_or_binary(&text, &changed),
        FileStat::Lines { added: 1, .. }
    ));
    let diff =
        super::unified::diff_sides(Some(&text), Some(&changed), super::FULL_FILE_CONTEXT).unwrap();
    let parsed = crate::diff::parse_unified(&diff);
    assert!(!parsed.binary);
    assert!(crate::diff::empty_diff_message(&parsed).is_none());
    assert!(
        parsed
            .lines
            .iter()
            .any(|line| line.text.contains("Binary files "))
    );

    let mut nulled = text.clone();
    nulled.insert(text.len() / 2, 0);
    assert!(matches!(
        super::oxide::lines_or_binary(&text, &nulled),
        FileStat::Binary
    ));
    let binary =
        super::unified::diff_sides(Some(&text), Some(&nulled), super::FULL_FILE_CONTEXT).unwrap();
    let parsed = crate::diff::parse_unified(&binary);
    assert!(parsed.binary);
    assert!(parsed.lines.is_empty());
}

#[test]
fn gitoxide_is_attempted_before_the_binary() {
    let order = std::cell::RefCell::new(Vec::new());
    let failed = super::prefer_gix(
        || {
            order.borrow_mut().push("gix");
            Err::<&str, _>(super::GitError::Message("gitoxide failed".to_owned()))
        },
        || {
            order.borrow_mut().push("git");
            Ok("from-git")
        },
    )
    .unwrap();
    assert_eq!(order.borrow().as_slice(), ["gix", "git"]);
    assert!(failed.used_binary);
    assert_eq!(failed.value, "from-git");

    order.borrow_mut().clear();
    let native = super::prefer_gix(
        || {
            order.borrow_mut().push("gix");
            Ok::<_, super::GitError>("from-gix")
        },
        || {
            order.borrow_mut().push("git");
            Ok("from-git")
        },
    )
    .unwrap();
    assert_eq!(order.borrow().as_slice(), ["gix"]);
    assert!(!native.used_binary);
    assert_eq!(native.value, "from-gix");
}

#[test]
fn added_file_numstat_3296_is_not_an_empty_diff() {
    let temp = temp_git();
    init_repo(&temp);
    fs::create_dir_all(temp.join("src")).unwrap();
    fs::write(temp.join("src/kept.rs"), "fn kept() {}\n").unwrap();
    git(&temp, &["add", "src/kept.rs"]);
    git(&temp, &["commit", "-m", "base"]);
    git(&temp, &["switch", "-c", "feature"]);
    let mut body = String::new();
    for n in 1..=3296 {
        body.push_str(&format!("fn line_{n}() {{}}\n"));
    }
    fs::write(temp.join("src/ui.rs"), &body).unwrap();
    git(&temp, &["add", "src/ui.rs"]);
    git(&temp, &["commit", "-m", "add ui"]);

    let compared = compare(&temp, "main", "feature").unwrap();
    let file = compared
        .files
        .iter()
        .find(|file| file.path == "src/ui.rs")
        .unwrap();
    match file.stat.list_mark() {
        Some(FileListMark::Counts { added, removed }) => {
            assert_eq!(added, "+3296");
            assert_eq!(removed, "\u{2212}0");
        }
        other => panic!("expected +3296 line counts, got {other:?}"),
    }
    let diff = super::file_diff(&temp, "main", "feature", "src/ui.rs", true).unwrap();
    let parsed = crate::diff::parse_unified(&diff.text);
    let added_lines = parsed
        .lines
        .iter()
        .filter(|line| line.kind == crate::diff::LineKind::Added && !line.text.is_empty())
        .count();
    assert!(
        crate::diff::empty_diff_message(&parsed).is_none(),
        "empty message {:?} used_binary {} added_lines {added_lines} head {}",
        crate::diff::empty_diff_message(&parsed),
        diff.used_binary,
        diff.text.chars().take(160).collect::<String>()
    );
    assert_eq!(added_lines, 3296, "used_binary {}", diff.used_binary);
    assert!(
        !diff.used_binary,
        "gitoxide should emit the added lines itself"
    );
    assert!(
        parsed
            .lines
            .iter()
            .any(|line| line.text.contains("fn line_1()"))
    );
    assert!(
        parsed
            .lines
            .iter()
            .any(|line| line.text.contains("fn line_3296()"))
    );
}

#[test]
fn whole_file_keeps_unchanged_lines_around_a_change() {
    let temp = temp_git();
    init_repo(&temp);
    let mut before = String::new();
    for n in 1..=40 {
        before.push_str(&format!("line {n}\n"));
    }
    fs::write(temp.join("notes.txt"), &before).unwrap();
    git(&temp, &["add", "notes.txt"]);
    git(&temp, &["commit", "-m", "base"]);
    git(&temp, &["switch", "-c", "feature"]);
    let after = before.replacen("line 20\n", "line 20 changed\n", 1);
    fs::write(temp.join("notes.txt"), &after).unwrap();
    git(&temp, &["add", "notes.txt"]);
    git(&temp, &["commit", "-m", "edit"]);

    let diff = super::file_diff(&temp, "main", "feature", "notes.txt", true).unwrap();
    let parsed = crate::diff::parse_unified(&diff.text);
    assert!(
        parsed
            .lines
            .iter()
            .any(|line| { line.kind == crate::diff::LineKind::Context && line.text == "line 1" })
    );
    assert!(
        parsed
            .lines
            .iter()
            .any(|line| { line.kind == crate::diff::LineKind::Context && line.text == "line 40" })
    );
    assert!(parsed.lines.iter().any(|line| {
        line.kind == crate::diff::LineKind::Added && line.text == "line 20 changed"
    }));
    assert!(
        parsed
            .lines
            .iter()
            .any(|line| { line.kind == crate::diff::LineKind::Removed && line.text == "line 20" })
    );
    assert!(crate::diff::empty_diff_message(&parsed).is_none());
}

#[test]
fn lines_inserted_at_the_start_stay_in_the_diff() {
    let temp = temp_git();
    init_repo(&temp);
    fs::write(temp.join("notes.txt"), "keep\nstay\n").unwrap();
    git(&temp, &["add", "notes.txt"]);
    git(&temp, &["commit", "-m", "base"]);
    git(&temp, &["switch", "-c", "feature"]);
    fs::write(temp.join("notes.txt"), "added\nkeep\nstay\n").unwrap();
    git(&temp, &["add", "notes.txt"]);
    git(&temp, &["commit", "-m", "insert"]);

    let diff = super::file_diff(&temp, "main", "feature", "notes.txt", true).unwrap();
    let parsed = crate::diff::parse_unified(&diff.text);
    assert!(
        parsed
            .lines
            .iter()
            .any(|line| { line.kind == crate::diff::LineKind::Added && line.text == "added" })
    );
    assert!(
        parsed
            .lines
            .iter()
            .any(|line| { line.kind == crate::diff::LineKind::Context && line.text == "keep" })
    );
    assert!(crate::diff::empty_diff_message(&parsed).is_none());
}

#[test]
fn object_hash_reads_sha256_and_linked_worktrees() {
    let sha256 = temp_git();
    git(&sha256, &["init", "--object-format=sha256", "-b", "main"]);
    assert_eq!(super::object_hash(&sha256), Some(ObjectHash::Sha256));

    let plain = temp_git();
    init_repo(&plain);
    fs::write(plain.join("a.txt"), "one\n").unwrap();
    git(&plain, &["add", "a.txt"]);
    git(&plain, &["commit", "-m", "base"]);
    let linked = plain.join("linked");
    git(&plain, &["worktree", "add", &linked.to_string_lossy()]);
    assert_eq!(super::object_hash(&linked), Some(ObjectHash::Sha1));

    let not_a_repo = TempDir::new("no-repo");
    assert_eq!(super::object_hash(&not_a_repo), None);
}
