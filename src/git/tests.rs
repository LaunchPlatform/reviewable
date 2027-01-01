use std::fmt::Write as _;
use std::fs;
use std::sync::atomic::AtomicBool;

use reviewable_model::ObjectHash;

use crate::test_support::TempDir;
use crate::test_support::git;

use super::ChangedFile;
use super::DiffRange;
use super::FileListMark;
use super::FileStat;
use super::compare;
use super::open_repo;
use super::sum_file_stats;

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
    assert_eq!(super::fallback_default(&branches, &branches), "master");
}

#[test]
fn fallback_default_keeps_a_local_branch_ahead_of_origin_main() {
    let local = vec!["develop".to_owned()];
    let branches = vec![
        "develop".to_owned(),
        "origin/feature".to_owned(),
        "origin/main".to_owned(),
    ];
    assert_eq!(super::fallback_default(&local, &branches), "develop");
    let release = vec!["release".to_owned()];
    assert_eq!(super::fallback_default(&release, &branches), "release");
}

#[test]
fn fallback_default_uses_origin_main_when_no_local_branch_exists() {
    let branches = vec!["origin/feature".to_owned(), "origin/main".to_owned()];
    assert_eq!(super::fallback_default(&[], &branches), "origin/main");
    let only_feature = vec!["origin/feature".to_owned()];
    assert_eq!(
        super::fallback_default(&[], &only_feature),
        "origin/feature"
    );
}

#[test]
fn preferred_default_keeps_a_local_branch_over_its_remote() {
    let branches = vec!["main".to_owned(), "origin/main".to_owned()];
    assert_eq!(
        super::preferred_default(&branches, "origin/main").as_deref(),
        Some("main")
    );
    let remote_only = vec!["feature".to_owned(), "origin/main".to_owned()];
    assert_eq!(
        super::preferred_default(&remote_only, "origin/main").as_deref(),
        Some("origin/main")
    );
    assert_eq!(
        super::preferred_default(&remote_only, "refs/remotes/origin/main").as_deref(),
        Some("origin/main")
    );
    let slashed = vec![
        "1.0".to_owned(),
        "origin/1.0".to_owned(),
        "origin/release/1.0".to_owned(),
        "release/1.0".to_owned(),
    ];
    assert_eq!(
        super::preferred_default(&slashed, "origin/release/1.0").as_deref(),
        Some("release/1.0")
    );
    assert_eq!(
        super::preferred_default(&slashed, "remotes/origin/release/1.0").as_deref(),
        Some("release/1.0")
    );
    let remote_slashed = vec![
        "1.0".to_owned(),
        "origin/1.0".to_owned(),
        "origin/release/1.0".to_owned(),
    ];
    assert_eq!(
        super::preferred_default(&remote_slashed, "origin/release/1.0").as_deref(),
        Some("origin/release/1.0")
    );
}

#[test]
fn branch_from_ref_keeps_remote_names_and_skips_remote_head() {
    let none: &[String] = &[];
    assert_eq!(
        super::branch_from_ref("refs/heads/feature", none),
        Some("feature")
    );
    assert_eq!(
        super::branch_from_ref("refs/heads/feature/HEAD", none),
        Some("feature/HEAD")
    );
    assert_eq!(
        super::branch_from_ref("refs/remotes/origin/pr-123", none),
        Some("origin/pr-123")
    );
    assert_eq!(
        super::branch_from_ref("refs/remotes/upstream/topic", none),
        Some("upstream/topic")
    );
    assert_eq!(
        super::branch_from_ref("refs/remotes/origin/feature/HEAD", none),
        Some("origin/feature/HEAD")
    );
    assert_eq!(
        super::branch_from_ref("refs/remotes/origin/HEAD", none),
        None
    );
    assert_eq!(super::branch_from_ref("refs/tags/v1", none), None);
    let slashed = vec!["foo/bar".to_owned()];
    assert_eq!(
        super::branch_from_ref("refs/remotes/foo/bar/HEAD", &slashed),
        None
    );
    assert_eq!(
        super::branch_from_ref("refs/remotes/foo/bar/main", &slashed),
        Some("foo/bar/main")
    );
    assert_eq!(
        super::branch_from_ref("refs/remotes/foo/bar/feature/HEAD", &slashed),
        Some("foo/bar/feature/HEAD")
    );
}

#[test]
fn url_host_reads_https_scp_and_ssh_urls() {
    assert_eq!(
        super::url_host("https://github.com/example/repo.git"),
        "github.com"
    );
    assert_eq!(
        super::url_host("https://user:token@github.com/example/repo.git"),
        "github.com"
    );
    assert_eq!(
        super::url_host("git@github.com:example/repo.git"),
        "github.com"
    );
    assert_eq!(
        super::url_host("ssh://git@ssh.github.com/example/repo.git"),
        "ssh.github.com"
    );
    assert_eq!(
        super::url_host("git@gitlab.com:example/repo.git"),
        "gitlab.com"
    );
    assert_eq!(
        super::url_host("https://github.com:443/example/repo"),
        "github.com"
    );
    assert_eq!(
        super::url_host("https://github.com:/example/repo.git"),
        "github.com:"
    );
    assert_eq!(super::url_host("/tmp/repo.git"), "");
    assert_eq!(super::url_host(""), "");
}

#[test]
fn host_for_remote_branch_prefers_the_longest_remote_name() {
    let hosts = vec![
        ("foo".to_owned(), "gitlab.com".to_owned()),
        ("foo/bar".to_owned(), "github.com".to_owned()),
    ];
    assert_eq!(
        super::host_for_remote_branch("foo/bar/main", &hosts),
        "github.com"
    );
    assert_eq!(
        super::host_for_remote_branch("foo/topic", &hosts),
        "gitlab.com"
    );
    assert_eq!(super::host_for_remote_branch("main", &hosts), "");
}

#[test]
fn a_colliding_local_name_does_not_take_the_remote_host() {
    let catalog = super::assemble_catalog(
        vec!["origin/topic".to_owned()],
        vec![
            ("origin/topic".to_owned(), "github.com".to_owned()),
            ("origin/other".to_owned(), "github.com".to_owned()),
        ],
    );
    assert_eq!(
        catalog.names,
        vec![
            "origin/other".to_owned(),
            "origin/topic".to_owned(),
            "refs/remotes/origin/topic".to_owned(),
        ]
    );
    assert_eq!(
        catalog.remote_tips,
        vec![
            super::RemoteTip {
                name: "origin/other".to_owned(),
                host: "github.com".to_owned(),
            },
            super::RemoteTip {
                name: "refs/remotes/origin/topic".to_owned(),
                host: "github.com".to_owned(),
            },
        ]
    );
}

#[test]
fn a_local_branch_keeps_its_name_when_a_remote_ref_matches() {
    let local = vec!["origin/topic".to_owned()];
    let remote = vec!["origin/topic".to_owned(), "origin/other".to_owned()];
    assert_eq!(
        super::merge_branch_names(local, &remote),
        vec![
            "origin/other".to_owned(),
            "origin/topic".to_owned(),
            "refs/remotes/origin/topic".to_owned(),
        ]
    );
}

fn branch_oid(dir: &std::path::Path, branch: &str) -> String {
    fs::read_to_string(dir.join(".git/refs/heads").join(branch))
        .unwrap_or_else(|err| panic!("reading {branch}: {err}"))
        .trim()
        .to_owned()
}

#[test]
fn remote_tracking_branches_join_the_pr_list() {
    let temp = temp_git();
    init_repo(&temp);
    fs::write(temp.join("a.txt"), "one\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "base"]);
    git(&temp, &["switch", "-c", "feature"]);
    fs::write(temp.join("a.txt"), "two\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "feature"]);
    let main = branch_oid(&temp, "main");
    let feature = branch_oid(&temp, "feature");
    git(&temp, &["update-ref", "refs/remotes/origin/main", &main]);
    git(
        &temp,
        &["update-ref", "refs/remotes/origin/pr-123", &feature],
    );
    git(&temp, &["update-ref", "refs/remotes/upstream/topic", &main]);
    git(
        &temp,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    git(&temp, &["pack-refs", "--all"]);

    let root = super::cli::toplevel(&temp).unwrap();
    let want = vec![
        "feature".to_owned(),
        "main".to_owned(),
        "origin/main".to_owned(),
        "origin/pr-123".to_owned(),
        "upstream/topic".to_owned(),
    ];
    assert_eq!(super::cli::branches(&root).unwrap(), want);
    assert_eq!(super::oxide::branches(&root).unwrap(), want);
    assert_eq!(super::cli::default_branch(&root, &want), "main");
    assert_eq!(super::oxide::default_branch(&root, &want).unwrap(), "main");

    let repo = open_repo(&temp).unwrap();
    assert_eq!(repo.branches, want);
    assert_eq!(repo.default_branch, "main");
    assert_eq!(repo.review_branch, "feature");
    let compared = compare(&repo.root, "main", "origin/pr-123").unwrap();
    assert!(compared.files.iter().any(|file| file.path == "a.txt"));

    git(
        &temp,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/repo.git",
        ],
    );
    git(
        &temp,
        &[
            "remote",
            "add",
            "upstream",
            "git@gitlab.com:example/repo.git",
        ],
    );
    let oxide = super::oxide::catalog(&root).unwrap();
    let cli = super::cli::catalog(&root).unwrap();
    assert_eq!(oxide, cli);
    assert_eq!(
        oxide.remote_tips,
        vec![
            super::RemoteTip {
                name: "origin/main".to_owned(),
                host: "github.com".to_owned(),
            },
            super::RemoteTip {
                name: "origin/pr-123".to_owned(),
                host: "github.com".to_owned(),
            },
            super::RemoteTip {
                name: "upstream/topic".to_owned(),
                host: "gitlab.com".to_owned(),
            },
        ]
    );
    assert!(
        !oxide
            .remote_tips
            .iter()
            .any(|tip| tip.name == "feature" || tip.name == "main")
    );

    let page = super::oxide::commits(&root, "origin/pr-123", 5).unwrap();
    let cli_page = super::cli::commits(&root, "origin/pr-123", 5).unwrap();
    assert_eq!(cli_page, page);
    assert_eq!(
        page.commits[0].branches,
        vec!["feature".to_owned(), "origin/pr-123".to_owned()]
    );
}

#[test]
fn a_push_only_remote_keeps_an_empty_fetch_host() {
    let temp = temp_git();
    init_repo(&temp);
    fs::write(temp.join("a.txt"), "one\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "base"]);
    let main = branch_oid(&temp, "main");
    git(
        &temp,
        &[
            "config",
            "remote.mirror.pushurl",
            "git@github.com:example/repo.git",
        ],
    );
    git(&temp, &["update-ref", "refs/remotes/mirror/main", &main]);
    let root = super::cli::toplevel(&temp).unwrap();
    let oxide = super::oxide::catalog(&root).unwrap();
    let cli = super::cli::catalog(&root).unwrap();
    assert_eq!(oxide, cli);
    let tip = oxide
        .remote_tips
        .iter()
        .find(|tip| tip.name == "mirror/main")
        .expect("a push-only remote still lists its tracking branch");
    assert_eq!(tip.host, "");
}

#[test]
fn origin_head_is_the_default_when_the_local_branch_is_gone() {
    let temp = temp_git();
    init_repo(&temp);
    fs::write(temp.join("a.txt"), "one\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "base"]);
    let main = branch_oid(&temp, "main");
    git(&temp, &["switch", "-c", "feature"]);
    git(&temp, &["branch", "-D", "main"]);
    git(&temp, &["update-ref", "refs/remotes/origin/main", &main]);
    git(
        &temp,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    let repo = open_repo(&temp).unwrap();
    assert_eq!(repo.default_branch, "origin/main");
    assert_eq!(repo.review_branch, "feature");
    assert!(!repo.branches.iter().any(|branch| branch == "origin/HEAD"));
}

#[test]
fn a_repository_with_only_remote_branches_still_opens() {
    let temp = temp_git();
    init_repo(&temp);
    fs::write(temp.join("a.txt"), "one\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "base"]);
    let main = branch_oid(&temp, "main");
    git(&temp, &["update-ref", "refs/remotes/origin/main", &main]);
    git(&temp, &["update-ref", "refs/remotes/other/side", &main]);
    git(
        &temp,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    git(&temp, &["switch", "--detach"]);
    git(&temp, &["branch", "-D", "main"]);
    let repo = open_repo(&temp).unwrap();
    assert_eq!(
        repo.branches,
        vec!["origin/main".to_owned(), "other/side".to_owned()]
    );
    assert_eq!(repo.default_branch, "origin/main");
    assert_eq!(repo.review_branch, "origin/main");
}

#[test]
fn a_fetched_origin_main_does_not_replace_the_local_default() {
    let temp = temp_git();
    init_repo(&temp);
    fs::write(temp.join("a.txt"), "one\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "base"]);
    let main = branch_oid(&temp, "main");
    git(&temp, &["switch", "-c", "develop"]);
    git(&temp, &["branch", "-D", "main"]);
    git(&temp, &["update-ref", "refs/remotes/origin/main", &main]);
    git(&temp, &["remote", "add", "origin", "."]);
    let root = super::cli::toplevel(&temp).unwrap();
    let branches = super::cli::branches(&root).unwrap();
    assert_eq!(super::oxide::branches(&root).unwrap(), branches);
    assert!(branches.iter().any(|branch| branch == "origin/main"));
    assert!(!branches.iter().any(|branch| branch == "origin/HEAD"));
    assert_eq!(super::cli::default_branch(&root, &branches), "develop");
    assert_eq!(
        super::oxide::default_branch(&root, &branches).unwrap(),
        "develop"
    );
    let repo = open_repo(&temp).unwrap();
    assert_eq!(repo.default_branch, "develop");
    assert_eq!(repo.review_branch, "develop");
}

#[test]
fn origin_head_uses_the_whole_branch_name() {
    let temp = temp_git();
    init_repo(&temp);
    fs::write(temp.join("a.txt"), "one\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "base"]);
    git(&temp, &["branch", "1.0"]);
    git(&temp, &["switch", "-c", "release/1.0"]);
    fs::write(temp.join("a.txt"), "two\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "release"]);
    let release = branch_oid(&temp, "release/1.0");
    git(
        &temp,
        &["update-ref", "refs/remotes/origin/release/1.0", &release],
    );
    git(&temp, &["update-ref", "refs/remotes/origin/1.0", &release]);
    git(
        &temp,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/release/1.0",
        ],
    );
    let root = super::cli::toplevel(&temp).unwrap();
    let branches = super::cli::branches(&root).unwrap();
    assert_eq!(super::oxide::branches(&root).unwrap(), branches);
    assert_eq!(super::cli::default_branch(&root, &branches), "release/1.0");
    assert_eq!(
        super::oxide::default_branch(&root, &branches).unwrap(),
        "release/1.0"
    );
    let repo = open_repo(&temp).unwrap();
    assert_eq!(repo.default_branch, "release/1.0");
}

#[test]
fn a_remote_ref_stays_selectable_when_a_local_branch_uses_its_name() {
    let temp = temp_git();
    init_repo(&temp);
    fs::write(temp.join("a.txt"), "local\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "base"]);
    git(&temp, &["branch", "origin/topic"]);
    fs::write(temp.join("a.txt"), "remote\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "remote tip"]);
    let remote_tip = branch_oid(&temp, "main");
    git(&temp, &["switch", "origin/topic"]);
    git(
        &temp,
        &["update-ref", "refs/remotes/origin/topic", &remote_tip],
    );
    let root = super::cli::toplevel(&temp).unwrap();
    let branches = super::cli::branches(&root).unwrap();
    assert_eq!(super::oxide::branches(&root).unwrap(), branches);
    assert!(branches.iter().any(|branch| branch == "origin/topic"));
    assert!(
        branches
            .iter()
            .any(|branch| branch == "refs/remotes/origin/topic")
    );
    let compared = compare(&root, "origin/topic", "refs/remotes/origin/topic").unwrap();
    assert!(compared.files.iter().any(|file| file.path == "a.txt"));

    let page = super::oxide::commits(&root, "main", 5).unwrap();
    let cli_page = super::cli::commits(&root, "main", 5).unwrap();
    assert_eq!(cli_page, page);
    let remote_commit = page
        .commits
        .iter()
        .find(|commit| commit.subject == "remote tip")
        .unwrap();
    assert!(
        remote_commit
            .branches
            .iter()
            .any(|branch| branch == "refs/remotes/origin/topic")
    );
    assert!(
        !remote_commit
            .branches
            .iter()
            .any(|branch| branch == "origin/topic")
    );
    assert_eq!(
        remote_commit
            .branches
            .iter()
            .filter(|branch| branch.as_str() == "refs/remotes/origin/topic")
            .count(),
        1
    );
}

#[test]
fn a_remote_whose_name_contains_a_slash_omits_its_head_pointer() {
    let temp = temp_git();
    init_repo(&temp);
    fs::write(temp.join("a.txt"), "one\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "base"]);
    let main = branch_oid(&temp, "main");
    git(&temp, &["remote", "add", "foo/bar", "."]);
    git(&temp, &["update-ref", "refs/remotes/foo/bar/main", &main]);
    git(
        &temp,
        &["update-ref", "refs/remotes/foo/bar/feature/HEAD", &main],
    );
    git(
        &temp,
        &[
            "symbolic-ref",
            "refs/remotes/foo/bar/HEAD",
            "refs/remotes/foo/bar/main",
        ],
    );
    let root = super::cli::toplevel(&temp).unwrap();
    let branches = super::cli::branches(&root).unwrap();
    assert_eq!(super::oxide::branches(&root).unwrap(), branches);
    assert!(branches.iter().any(|branch| branch == "foo/bar/main"));
    assert!(
        branches
            .iter()
            .any(|branch| branch == "foo/bar/feature/HEAD")
    );
    assert!(!branches.iter().any(|branch| branch == "foo/bar/HEAD"));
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
    let diff = super::file_diff(
        &repo.root,
        "main",
        "feature",
        "src/lib.rs",
        DiffRange::ThreeDot,
    )
    .unwrap();
    assert!(diff.text.contains("fn added()"), "{}", diff.text);
    assert!(!diff.used_binary);
    let same = super::file_diff(
        &repo.root,
        "main",
        "feature",
        "notes.txt",
        DiffRange::ThreeDot,
    )
    .unwrap();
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
fn both_backends_count_separated_edits_in_one_patch() {
    let root = temp_git();
    init_repo(&root);
    fs::write(root.join("file"), "a\nb\nc\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "base"]);
    fs::write(root.join("file"), "A\nb\nC\n").unwrap();
    git(&root, &["commit", "-am", "edits"]);
    for list in [super::oxide::name_status, super::cli::name_status] {
        let (_, files) = list(&root, "HEAD^", "HEAD", DiffRange::TwoDot).unwrap();
        assert_eq!(files[0].hunk_count, 2);
    }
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
    let mut rewritten = String::new();
    for index in 0..12 {
        let _ = writeln!(rewritten, "n{index}");
    }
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
        (FileStat::Lines { added: 1, .. }, 1)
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
        (FileStat::Binary, 0)
    ));
    let binary =
        super::unified::diff_sides(Some(&text), Some(&nulled), super::FULL_FILE_CONTEXT).unwrap();
    let parsed = crate::diff::parse_unified(&binary);
    assert!(parsed.binary);
    assert!(parsed.lines.is_empty(), "binary diff has no text lines");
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
        let _ = writeln!(body, "fn line_{n}() {{}}");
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
    let diff =
        super::file_diff(&temp, "main", "feature", "src/ui.rs", DiffRange::ThreeDot).unwrap();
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
        let _ = writeln!(before, "line {n}");
    }
    fs::write(temp.join("notes.txt"), &before).unwrap();
    git(&temp, &["add", "notes.txt"]);
    git(&temp, &["commit", "-m", "base"]);
    git(&temp, &["switch", "-c", "feature"]);
    let after = before.replacen("line 20\n", "line 20 changed\n", 1);
    fs::write(temp.join("notes.txt"), &after).unwrap();
    git(&temp, &["add", "notes.txt"]);
    git(&temp, &["commit", "-m", "edit"]);

    let diff =
        super::file_diff(&temp, "main", "feature", "notes.txt", DiffRange::ThreeDot).unwrap();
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

    let diff =
        super::file_diff(&temp, "main", "feature", "notes.txt", DiffRange::ThreeDot).unwrap();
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

fn diff_body(text: &str) -> Vec<(crate::diff::LineKind, Option<u32>, Option<u32>, String)> {
    crate::diff::parse_unified(text)
        .lines
        .into_iter()
        .map(|line| (line.kind, line.old_no, line.new_no, line.text))
        .collect()
}

/// A diverged history with an add, edit, delete, and rename on the After side.
fn diverged_repo() -> TempDir {
    let temp = temp_git();
    init_repo(&temp);
    fs::create_dir_all(temp.join("src")).unwrap();
    fs::write(temp.join("src/lib.rs"), "fn a() {}\nfn b() {}\nfn c() {}\n").unwrap();
    fs::write(temp.join("gone.txt"), "bye\n").unwrap();
    fs::write(
        temp.join("old_name.rs"),
        "fn moved() {\n    let one = 1;\n    let two = 2;\n}\n",
    )
    .unwrap();
    git(&temp, &["add", "."]);
    git(&temp, &["commit", "-m", "base"]);
    git(&temp, &["switch", "-c", "feature"]);
    fs::write(
        temp.join("src/lib.rs"),
        "fn a() {}\nfn b2() {}\nfn c() {}\nfn d() {}\n",
    )
    .unwrap();
    fs::write(temp.join("new.txt"), "hello\n").unwrap();
    git(&temp, &["rm", "-q", "gone.txt"]);
    git(&temp, &["mv", "old_name.rs", "new_name.rs"]);
    git(&temp, &["add", "."]);
    git(&temp, &["commit", "-m", "feature"]);
    git(&temp, &["switch", "main"]);
    fs::write(temp.join("main_only.txt"), "main\n").unwrap();
    git(&temp, &["add", "."]);
    git(&temp, &["commit", "-m", "main moves on"]);
    git(&temp, &["switch", "feature"]);
    temp
}

#[test]
fn cli_mode_only_diff_keeps_the_pinned_text_on_both_sides() {
    let temp = temp_git();
    init_repo(&temp);
    temp.write("mode.rs", "fn shared() {}\n");
    git(&temp, &["add", "--chmod=-x", "mode.rs"]);
    git(&temp, &["commit", "-m", "base"]);
    git(&temp, &["switch", "-c", "feature"]);
    git(&temp, &["update-index", "--chmod=+x", "mode.rs"]);
    git(&temp, &["commit", "-m", "executable"]);
    temp.write("mode.rs", "fn dirty() {}\n");
    let base = super::commit_id(&temp, "main").unwrap();
    let review = super::commit_id(&temp, "feature").unwrap();
    let paths = super::DiffPaths {
        before: "mode.rs",
        current: "mode.rs",
    };
    let diff = super::cli::file_diff(&temp, &base, &review, paths, DiffRange::TwoDot, 3).unwrap();
    assert_eq!(diff, super::unified::identical_unified("fn shared() {}\n"));
}

#[test]
fn gitoxide_and_the_binary_agree_on_a_diverged_history() {
    let temp = diverged_repo();
    let root = super::cli::toplevel(&temp).unwrap();
    assert_eq!(super::oxide::toplevel(&temp).unwrap(), root);

    let branches = super::cli::branches(&root).unwrap();
    assert_eq!(branches, vec!["feature".to_owned(), "main".to_owned()]);
    assert_eq!(super::oxide::branches(&root).unwrap(), branches);
    assert_eq!(
        super::oxide::default_branch(&root, &branches).unwrap(),
        super::cli::default_branch(&root, &branches)
    );
    assert_eq!(
        super::oxide::current_branch(&root).unwrap(),
        super::cli::current_branch(&root)
    );

    let base = super::cli::merge_base(&root, "main", "feature").unwrap();
    assert!(base.is_some());
    assert_eq!(
        super::oxide::merge_base(&root, "main", "feature").unwrap(),
        base
    );

    let (cli_three_dot, mut cli_files) =
        super::cli::name_status(&root, "main", "feature", DiffRange::ThreeDot).unwrap();
    let (gix_three_dot, mut gix_files) =
        super::oxide::name_status(&root, "main", "feature", DiffRange::ThreeDot).unwrap();
    cli_files.sort_by(|a, b| a.path.cmp(&b.path));
    gix_files.sort_by(|a, b| a.path.cmp(&b.path));
    assert!(cli_three_dot && gix_three_dot);
    assert_eq!(gix_files, cli_files);
    let paths: Vec<&str> = cli_files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, ["gone.txt", "new.txt", "new_name.rs", "src/lib.rs"]);
    assert!(
        !paths.contains(&"main_only.txt"),
        "three-dot compares against the merge base"
    );

    for change in &cli_files {
        let paths = change.diff_paths();
        let cli =
            super::cli::file_diff(&root, "main", "feature", paths, DiffRange::ThreeDot, 3).unwrap();
        let gix = super::oxide::file_diff(&root, "main", "feature", paths, DiffRange::ThreeDot, 3)
            .unwrap();
        assert_eq!(diff_body(&gix), diff_body(&cli), "{}", change.path);
        if change.path == "new_name.rs" {
            let body: Vec<_> = diff_body(&gix)
                .into_iter()
                .filter(|(kind, ..)| *kind != crate::diff::LineKind::HunkHeader)
                .collect();
            assert_eq!(body.len(), 4);
            assert!(
                body.iter()
                    .all(|(_, old, new, _)| old.is_some() && old == new)
            );
        }
    }

    for (rev, path) in [
        ("feature", "src/lib.rs"),
        ("main", "gone.txt"),
        ("main", "new.txt"),
    ] {
        assert_eq!(
            super::oxide::blob_text(&root, rev, path).unwrap(),
            super::cli::blob_text(&root, rev, path).unwrap(),
            "{rev}:{path}"
        );
    }
    assert_eq!(
        super::oxide::object_hash(&root).unwrap(),
        super::cli::object_hash(&root).unwrap()
    );
}

#[test]
fn both_backends_use_a_two_dot_diff_without_a_merge_base() {
    let temp = temp_git();
    init_repo(&temp);
    fs::write(temp.join("a.txt"), "one\n").unwrap();
    git(&temp, &["add", "."]);
    git(&temp, &["commit", "-m", "main"]);
    git(&temp, &["switch", "--orphan", "other"]);
    fs::write(temp.join("b.txt"), "two\n").unwrap();
    git(&temp, &["add", "."]);
    git(&temp, &["commit", "-m", "other"]);
    let root = super::cli::toplevel(&temp).unwrap();

    assert_eq!(
        super::cli::merge_base(&root, "main", "other").unwrap(),
        None
    );
    assert_eq!(
        super::oxide::merge_base(&root, "main", "other").unwrap(),
        None
    );
    let (cli_three_dot, mut cli_files) =
        super::cli::name_status(&root, "main", "other", DiffRange::ThreeDot).unwrap();
    let (gix_three_dot, mut gix_files) =
        super::oxide::name_status(&root, "main", "other", DiffRange::ThreeDot).unwrap();
    cli_files.sort_by(|a, b| a.path.cmp(&b.path));
    gix_files.sort_by(|a, b| a.path.cmp(&b.path));
    assert!(!cli_three_dot && !gix_three_dot);
    assert_eq!(gix_files, cli_files);
    let statuses: Vec<(&str, &str)> = cli_files
        .iter()
        .map(|file| (file.status.as_str(), file.path.as_str()))
        .collect();
    assert_eq!(statuses, [("D", "a.txt"), ("A", "b.txt")]);
}

#[test]
fn the_binary_reports_a_missing_blob_and_rejects_a_missing_rev() {
    let temp = diverged_repo();
    let root = super::cli::toplevel(&temp).unwrap();
    assert_eq!(
        super::cli::blob_text(&root, "feature", "no/such/file").unwrap(),
        None
    );
    assert_eq!(
        super::oxide::blob_text(&root, "feature", "no/such/file").unwrap(),
        None
    );
    assert!(
        super::cli::merge_base(&root, "main", "no-such-branch")
            .unwrap()
            .is_none()
    );
    assert!(super::cli::toplevel(&temp.join("..").join("not-a-repo-dir")).is_err());
}

#[test]
fn commits_and_compare_commits_agree_between_gitoxide_and_the_binary() {
    let temp = temp_git();
    init_repo(&temp);
    fs::write(temp.join("a.txt"), "one\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "first commit"]);
    fs::write(temp.join("a.txt"), "one\ntwo\n").unwrap();
    git(&temp, &["add", "a.txt"]);
    git(&temp, &["commit", "-m", "second commit"]);
    git(&temp, &["switch", "-c", "feature"]);
    fs::write(temp.join("b.txt"), "feature line\n").unwrap();
    git(&temp, &["add", "b.txt"]);
    git(&temp, &["commit", "-m", "third commit on feature"]);
    let root = super::cli::toplevel(&temp).unwrap();

    let gix_page = super::oxide::commits(&root, "feature", 10).unwrap();
    let cli_page = super::cli::commits(&root, "feature", 10).unwrap();
    assert_eq!(gix_page, cli_page);
    assert!(!gix_page.has_more);
    assert_eq!(gix_page.commits.len(), 3);
    assert_eq!(gix_page.commits[0].subject, "third commit on feature");
    assert_eq!(gix_page.commits[0].branches, vec!["feature".to_owned()]);
    assert_eq!(gix_page.commits[1].subject, "second commit");
    assert_eq!(gix_page.commits[1].branches, vec!["main".to_owned()]);
    assert_eq!(gix_page.commits[2].subject, "first commit");
    assert_eq!(gix_page.commits[2].parents, Vec::<String>::new());

    let limited_gix = super::oxide::commits(&root, "feature", 2).unwrap();
    let limited_cli = super::cli::commits(&root, "feature", 2).unwrap();
    assert_eq!(limited_gix, limited_cli);
    assert!(limited_gix.has_more);
    assert_eq!(limited_gix.commits.len(), 2);

    let oldest = &gix_page.commits[2].oid;
    let newest = &gix_page.commits[0].oid;
    let forward = super::compare_commits(&root, oldest, newest).unwrap();
    assert!(!forward.three_dot);
    let forward_paths: Vec<&str> = forward
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!(forward_paths, ["a.txt", "b.txt"]);

    // Two-dot commit diff works in reverse order too (swapped commits).
    let reversed = super::compare_commits(&root, newest, oldest).unwrap();
    assert!(!reversed.three_dot);
    let reversed_b = reversed
        .files
        .iter()
        .find(|file| file.path == "b.txt")
        .unwrap();
    assert_eq!(reversed_b.status, "D");

    // Both backends agree on two-dot commit comparison.
    let (_, mut cli_rev) =
        super::cli::name_status(&root, newest, oldest, DiffRange::TwoDot).unwrap();
    let (_, mut gix_rev) =
        super::oxide::name_status(&root, newest, oldest, DiffRange::TwoDot).unwrap();
    cli_rev.sort_by(|a, b| a.path.cmp(&b.path));
    gix_rev.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(gix_rev, cli_rev);

    // Root commit diffs against the empty tree and agrees across both backends.
    let (_, gix_root) =
        super::oxide::name_status(&root, super::EMPTY_TREE_SHA1, oldest, DiffRange::TwoDot)
            .unwrap();
    let (_, cli_root) =
        super::cli::name_status(&root, super::EMPTY_TREE_SHA1, oldest, DiffRange::TwoDot).unwrap();
    assert_eq!(gix_root, cli_root);
    assert_eq!(gix_root.len(), 1);
    assert_eq!(gix_root[0].path, "a.txt");
    assert_eq!(gix_root[0].status, "A");
    let root_diff = super::file_diff(
        &root,
        super::EMPTY_TREE_SHA1,
        oldest,
        "a.txt",
        DiffRange::TwoDot,
    )
    .unwrap();
    let parsed_root = crate::diff::parse_unified(&root_diff.text);
    assert!(
        parsed_root
            .lines
            .iter()
            .any(|line| line.kind == crate::diff::LineKind::Added && line.text == "one")
    );
}

fn wait_wakeups(counter: &std::sync::atomic::AtomicUsize, at_least: usize) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while counter.load(std::sync::atomic::Ordering::Relaxed) < at_least {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {at_least} wakeup callbacks, saw {}",
            counter.load(std::sync::atomic::Ordering::Relaxed)
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn commit_stream_pages_incrementally_without_gaps_or_duplicates() {
    let temp = temp_git();
    init_repo(&temp);
    for n in 1..=23 {
        fs::write(temp.join("log.txt"), format!("commit {n}\n")).unwrap();
        git(&temp, &["add", "log.txt"]);
        git(&temp, &["commit", "-m", &format!("commit {n}")]);
    }
    let root = super::cli::toplevel(&temp).unwrap();
    let expected = super::commits(&root, "main", 100).unwrap();
    assert_eq!(expected.commits.len(), 23);
    assert!(!expected.has_more);

    let wakeups = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let wakeups_worker = std::sync::Arc::clone(&wakeups);
    let stream = super::CommitStream::open(&root, "main", 7, move || {
        wakeups_worker.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    })
    .unwrap();

    let recv_page = |stream: &super::CommitStream| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match stream.try_recv() {
                Ok(result) => return result.unwrap(),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "timed out waiting for commit page"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    panic!("commit stream closed unexpectedly");
                }
            }
        }
    };

    let first = recv_page(&stream);
    assert!(first.has_more);
    assert_eq!(first.commits.len(), 7);
    // The page is queued, then the callback runs. A receiver can see the page first.
    wait_wakeups(&wakeups, 1);

    let mut collected = first.commits;
    loop {
        assert!(stream.request_more(7));
        let page = recv_page(&stream);
        collected.extend(page.commits);
        if !page.has_more {
            break;
        }
    }
    assert_eq!(collected, expected.commits);
    wait_wakeups(&wakeups, 4);

    // CLI stream produces the exact same sequence across pages.
    let (req_tx, req_rx) = std::sync::mpsc::channel();
    let (page_tx, page_rx) = std::sync::mpsc::channel();
    let cli_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cli_cancel_worker = std::sync::Arc::clone(&cli_cancel);
    let cli_wakeups = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let cli_wakeups_worker = std::sync::Arc::clone(&cli_wakeups);
    let handle = std::thread::spawn(move || {
        super::cli::stream_commits(
            &root,
            "main",
            7,
            &req_rx,
            &page_tx,
            &cli_cancel_worker,
            &move || {
                cli_wakeups_worker.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            },
        );
    });
    let mut cli_collected = Vec::new();
    let mut first_page = page_rx.recv().unwrap().unwrap();
    cli_collected.append(&mut first_page.commits);
    while first_page.has_more {
        req_tx.send(7).unwrap();
        first_page = page_rx.recv().unwrap().unwrap();
        cli_collected.append(&mut first_page.commits);
    }
    drop(req_tx);
    handle.join().unwrap();
    assert_eq!(cli_collected, expected.commits);
    assert!(
        cli_wakeups.load(std::sync::atomic::Ordering::Relaxed) >= 4,
        "CLI stream must invoke wakeup callback for each page"
    );
}

#[test]
fn commit_stream_open_cancels_on_drop_and_respects_open_blocking_cancellation() {
    let temp = temp_git();
    init_repo(&temp);
    for n in 1..=10 {
        fs::write(temp.join("log.txt"), format!("commit {n}\n")).unwrap();
        git(&temp, &["add", "log.txt"]);
        git(&temp, &["commit", "-m", &format!("commit {n}")]);
    }
    let root = super::cli::toplevel(&temp).unwrap();

    // Dropping a CommitStream signals cooperative cancellation to its worker.
    let cancel_stream = super::CommitStream::open(&root, "main", 5, || {}).unwrap();
    let cancel_flag = cancel_stream.cancel_flag();
    assert!(!cancel_flag.load(std::sync::atomic::Ordering::Relaxed));
    drop(cancel_stream);
    assert!(
        cancel_flag.load(std::sync::atomic::Ordering::Relaxed),
        "dropping CommitStream must signal cooperative cancellation"
    );

    // Pre-cancelled open_blocking returns Ok(None) immediately.
    let pre_cancelled = std::sync::atomic::AtomicBool::new(true);
    let skipped =
        super::CommitStream::open_blocking(&root, "main", 5, &pre_cancelled, || {}).unwrap();
    assert!(
        skipped.is_none(),
        "open_blocking must return Ok(None) when cancelled"
    );
}

fn stat_file(path: &str, stat: FileStat) -> ChangedFile {
    ChangedFile {
        hunk_count: 0,
        status: "M".to_owned(),
        path: path.to_owned(),
        old_path: None,
        stat,
    }
}

#[test]
fn sum_file_stats_adds_text_lines_and_skips_markers() {
    let files = vec![
        stat_file(
            "a.rs",
            FileStat::Lines {
                added: 10,
                removed: 2,
            },
        ),
        stat_file(
            "b.rs",
            FileStat::Lines {
                added: 3,
                removed: 0,
            },
        ),
        stat_file("c.rs", FileStat::Renamed),
        stat_file("d.bin", FileStat::Binary),
        stat_file("e.rs", FileStat::Copied),
        stat_file("f.rs", FileStat::Unknown),
    ];
    assert_eq!(
        sum_file_stats(&files),
        FileStat::Lines {
            added: 13,
            removed: 2
        }
    );
}

#[test]
fn sum_file_stats_is_binary_only_when_no_file_has_line_counts() {
    let files = vec![
        stat_file("a.bin", FileStat::Binary),
        stat_file("b.rs", FileStat::Renamed),
    ];
    assert_eq!(sum_file_stats(&files), FileStat::Binary);
}

#[test]
fn tracking_refspec_writes_only_remote_tracking_refs() {
    assert_eq!(
        super::read::tracking_refspec("origin"),
        "+refs/heads/*:refs/remotes/origin/*"
    );
    let tip = super::read::tracking_tip("origin", "refs/heads/main").unwrap();
    assert_eq!(tip.full, "refs/remotes/origin/main");
    assert_eq!(tip.display, "origin/main");
    let plus = super::read::tracking_tip("origin", "refs/heads/feature+wip").unwrap();
    assert_eq!(plus.full, "refs/remotes/origin/feature+wip");
    assert_eq!(plus.display, "origin/feature+wip");
    let at = super::read::tracking_tip("origin", "refs/heads/user@host").unwrap();
    assert_eq!(at.full, "refs/remotes/origin/user@host");
    assert!(super::read::tracking_tip("origin", "refs/heads/main").is_some());
    assert!(super::read::tracking_tip("origin", "refs/notes/x").is_none());
    assert!(super::read::tracking_tip("origin", "refs/heads/feature^wip").is_none());
    assert!(super::read::tracking_tip("origin", "refs/heads/a..b").is_none());
    assert!(super::read::tracking_tip("origin", "refs/heads/@{1}").is_none());
    assert!(!super::read::safe_remote_name("-origin"));
    assert!(!super::read::safe_remote_name("origin*"));
    assert!(super::read::safe_remote_name("origin"));
    assert!(super::read::safe_remote_name("team/origin"));
}

#[test]
fn fetch_updates_remote_tracking_refs_and_leaves_the_branch_alone() {
    let origin = bare_with_file("one\n");
    let local = clone_of(&origin);
    let other = clone_of(&origin);
    fs::write(other.join("file.txt"), "two\n").unwrap();
    git(&other, &["add", "file.txt"]);
    git(&other, &["commit", "-m", "two"]);
    git(&other, &["tag", "v1"]);
    git(&other, &["push"]);
    git(&other, &["push", "origin", "v1"]);
    git(&local, &["config", "remote.origin.tagOpt", "--tags"]);

    let before = rev(&local, "refs/heads/main");
    assert_ne!(before, rev(&other, "HEAD"));
    let cancel = AtomicBool::new(false);
    git(
        &local,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/heads/*",
        ],
    );
    let fetched = super::fetch_remotes(&local, &cancel).unwrap().unwrap();
    assert!(
        !fetched.used_binary,
        "local file remotes are fetched by gitoxide, binary={}",
        fetched.used_binary
    );
    assert_eq!(fetched.remotes, vec!["origin".to_owned()]);
    assert_eq!(rev(&local, "refs/heads/main"), before);
    assert_eq!(rev(&local, "refs/remotes/origin/main"), rev(&other, "HEAD"));
    assert_eq!(fs::read_to_string(local.join("file.txt")).unwrap(), "one\n");
    let tag = std::process::Command::new("git")
        .arg("-C")
        .arg(&*local)
        .args(["rev-parse", "--verify", "--quiet", "refs/tags/v1"])
        .status()
        .unwrap();
    assert!(!tag.success(), "fetch must not create tags");
    assert_eq!(
        config_get(&local, "remote.origin.fetch"),
        "+refs/heads/*:refs/heads/*"
    );
}

#[test]
fn git_binary_fetch_also_refuses_to_move_local_branches() {
    let origin = bare_with_file("one\n");
    let local = clone_of(&origin);
    let other = clone_of(&origin);
    fs::write(other.join("file.txt"), "two\n").unwrap();
    git(&other, &["add", "file.txt"]);
    git(&other, &["commit", "-m", "two"]);
    git(&other, &["push"]);
    git(
        &local,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/heads/*",
        ],
    );
    let before = rev(&local, "refs/heads/main");
    git(&local, &["update-ref", "refs/remotes/origin/gone", &before]);
    git(&local, &["config", "fetch.prune", "true"]);
    let cancel = AtomicBool::new(false);
    super::cli::fetch_remote(&local, "origin", &cancel).unwrap();
    assert_eq!(rev(&local, "refs/heads/main"), before);
    assert_eq!(rev(&local, "refs/remotes/origin/main"), rev(&other, "HEAD"));
    assert_eq!(rev(&local, "refs/remotes/origin/gone"), before);
    assert_eq!(fs::read_to_string(local.join("file.txt")).unwrap(), "one\n");
}

#[test]
fn fetch_reports_a_failed_remote_without_hiding_one_that_succeeded() {
    let origin = bare_with_file("one\n");
    let local = clone_of(&origin);
    let other = clone_of(&origin);
    fs::write(other.join("file.txt"), "two\n").unwrap();
    git(&other, &["add", "file.txt"]);
    git(&other, &["commit", "-m", "two"]);
    git(&other, &["push"]);
    git(
        &local,
        &["remote", "add", "broken", "/this/path/does/not/exist"],
    );
    let cancel = AtomicBool::new(false);
    let fetched = super::fetch_remotes(&local, &cancel).unwrap().unwrap();
    assert_eq!(fetched.remotes, vec!["origin".to_owned()]);
    assert_eq!(fetched.failed.len(), 1);
    assert!(fetched.summary().contains("1 remote failed."));
    assert!(
        fetched.summary().contains("broken:"),
        "status should keep the failed remote's reason: {}",
        fetched.summary()
    );
    assert_eq!(rev(&local, "refs/remotes/origin/main"), rev(&other, "HEAD"));
}

#[test]
fn fetch_of_a_repo_without_remotes_changes_nothing() {
    let temp = temp_git();
    init_repo(&temp);
    fs::write(temp.join("file.txt"), "one\n").unwrap();
    git(&temp, &["add", "file.txt"]);
    git(&temp, &["commit", "-m", "one"]);
    let before = rev(&temp, "HEAD");
    let cancel = AtomicBool::new(false);
    let err = super::fetch_remotes(&temp, &cancel).unwrap_err();
    assert!(
        err.to_string().contains("no remotes"),
        "unexpected error: {err}"
    );
    assert_eq!(rev(&temp, "HEAD"), before);
}

#[test]
fn cancelled_fetch_does_not_run() {
    let origin = bare_with_file("one\n");
    let local = clone_of(&origin);
    let before = rev(&local, "HEAD");
    let cancel = AtomicBool::new(true);
    assert!(super::fetch_remotes(&local, &cancel).unwrap().is_none());
    assert_eq!(rev(&local, "HEAD"), before);
}

#[test]
fn pull_refuses_a_branch_without_upstream_and_a_detached_head() {
    let origin = bare_with_file("one\n");
    let local = clone_of(&origin);
    let cancel = AtomicBool::new(false);
    git(&local, &["switch", "-c", "topic"]);
    let untracked = super::pull_upstream(&local, || true, &cancel).unwrap_err();
    assert!(
        untracked.to_string().contains("topic has no upstream"),
        "unexpected error: {untracked}"
    );
    git(&local, &["switch", "--detach", "HEAD"]);
    let detached = super::pull_upstream(&local, || true, &cancel).unwrap_err();
    assert!(
        detached.to_string().contains("Detached HEAD"),
        "unexpected error: {detached}"
    );
}

#[test]
fn pull_fast_forwards_a_branch_whose_name_contains_a_plus() {
    let origin = bare_with_file("one\n");
    let local = clone_of(&origin);
    git(&local, &["switch", "-c", "feature+wip"]);
    git(&local, &["push", "-u", "origin", "feature+wip"]);
    let other = clone_of(&origin);
    git(&other, &["fetch", "origin", "feature+wip"]);
    git(&other, &["switch", "feature+wip"]);
    fs::write(other.join("file.txt"), "two\n").unwrap();
    git(&other, &["add", "file.txt"]);
    git(&other, &["commit", "-m", "two"]);
    git(&other, &["push"]);
    let cancel = AtomicBool::new(false);
    match super::cli::upstream_setup(&local, &cancel).unwrap() {
        super::read::UpstreamSetup::Ready { full, display, .. } => {
            assert_eq!(full, "refs/remotes/origin/feature+wip");
            assert_eq!(display, "origin/feature+wip");
        }
        super::read::UpstreamSetup::Detached => panic!("detached"),
        super::read::UpstreamSetup::Untracked { branch } => panic!("untracked {branch}"),
        super::read::UpstreamSetup::Unmapped { branch, upstream } => {
            panic!("unmapped {branch} {upstream}");
        }
    }
    let before = rev(&local, "HEAD");
    assert!(
        super::pull_upstream(&local, || false, &cancel)
            .unwrap()
            .is_none()
    );
    assert_eq!(rev(&local, "HEAD"), before);
    assert_eq!(fs::read_to_string(local.join("file.txt")).unwrap(), "one\n");
    let report = super::pull_upstream(&local, || true, &cancel)
        .unwrap()
        .unwrap();
    assert!(report.reload);
    assert_eq!(report.summary, "Pulled origin/feature+wip.");
    assert_eq!(fs::read_to_string(local.join("file.txt")).unwrap(), "two\n");
}

#[test]
fn cli_remote_list_keeps_every_name_past_eight_kibibytes() {
    let temp = temp_git();
    init_repo(&temp);
    for index in 0..400 {
        let name = format!("remote-{index:04}-{}", "x".repeat(24));
        git(
            &temp,
            &[
                "remote",
                "add",
                &name,
                &format!("/tmp/reviewable-missing-{index}"),
            ],
        );
    }
    let cancel = AtomicBool::new(false);
    let names = super::cli::remote_names(&temp, &cancel).unwrap();
    assert_eq!(names.len(), 400);
    assert_eq!(names[399], format!("remote-0399-{}", "x".repeat(24)));
}

#[test]
fn pull_fast_forwards_the_checked_out_branch_and_the_worktree() {
    let origin = bare_with_file("one\n");
    let local = clone_of(&origin);
    let other = clone_of(&origin);
    fs::write(other.join("file.txt"), "two\n").unwrap();
    git(&other, &["add", "file.txt"]);
    git(&other, &["commit", "-m", "two"]);
    git(&other, &["push"]);
    git(
        &local,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/heads/*",
        ],
    );
    let before = rev(&local, "HEAD");
    let cancel = AtomicBool::new(false);
    let report = super::pull_upstream(&local, || true, &cancel)
        .unwrap()
        .unwrap();
    assert!(report.reload);
    assert_eq!(report.summary, "Pulled origin/main.");
    assert_ne!(rev(&local, "HEAD"), before);
    assert_eq!(rev(&local, "HEAD"), rev(&other, "HEAD"));
    assert_eq!(fs::read_to_string(local.join("file.txt")).unwrap(), "two\n");
    assert_eq!(
        config_get(&local, "remote.origin.fetch"),
        "+refs/heads/*:refs/heads/*"
    );
}

#[test]
fn pull_leaves_a_dirty_overlapping_file_unchanged() {
    let origin = bare_with_file("one\n");
    let local = clone_of(&origin);
    let other = clone_of(&origin);
    fs::write(other.join("file.txt"), "two\n").unwrap();
    git(&other, &["add", "file.txt"]);
    git(&other, &["commit", "-m", "two"]);
    git(&other, &["push"]);
    fs::write(local.join("file.txt"), "dirty\n").unwrap();
    let before = rev(&local, "HEAD");
    let cancel = AtomicBool::new(false);
    let err = super::pull_upstream(&local, || true, &cancel).unwrap_err();
    let message = err.to_string().to_ascii_lowercase();
    assert!(
        message.contains("local changes") || message.contains("overwritten"),
        "unexpected error: {err}"
    );
    assert_eq!(rev(&local, "HEAD"), before);
    assert_eq!(
        fs::read_to_string(local.join("file.txt")).unwrap(),
        "dirty\n"
    );
}

#[test]
fn pull_leaves_a_diverged_branch_and_its_worktree_unchanged() {
    let origin = bare_with_file("one\n");
    let local = clone_of(&origin);
    let other = clone_of(&origin);
    fs::write(local.join("file.txt"), "local\n").unwrap();
    git(&local, &["add", "file.txt"]);
    git(&local, &["commit", "-m", "local"]);
    fs::write(other.join("file.txt"), "remote\n").unwrap();
    git(&other, &["add", "file.txt"]);
    git(&other, &["commit", "-m", "remote"]);
    git(&other, &["push"]);
    let before = rev(&local, "HEAD");
    let cancel = AtomicBool::new(false);
    let err = super::pull_upstream(&local, || true, &cancel).unwrap_err();
    assert!(
        err.to_string()
            .to_ascii_lowercase()
            .contains("fast-forward"),
        "unexpected error: {err}"
    );
    assert_eq!(rev(&local, "HEAD"), before);
    assert_eq!(
        fs::read_to_string(local.join("file.txt")).unwrap(),
        "local\n"
    );
}

fn bare_with_file(contents: &str) -> TempDir {
    let seed = temp_git();
    init_repo(&seed);
    fs::write(seed.join("file.txt"), contents).unwrap();
    git(&seed, &["add", "file.txt"]);
    git(&seed, &["commit", "-m", "one"]);
    let origin = temp_git();
    git(&origin, &["clone", "--bare", seed.to_str().unwrap(), "."]);
    origin
}

fn clone_of(origin: &std::path::Path) -> TempDir {
    let local = temp_git();
    git(&local, &["clone", origin.to_str().unwrap(), "."]);
    local
}

fn rev(root: &std::path::Path, spec: &str) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", spec])
        .output()
        .unwrap();
    assert!(output.status.success(), "{spec}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn config_get(root: &std::path::Path, key: &str) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["config", "--get", key])
        .output()
        .unwrap();
    assert!(output.status.success(), "{key}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn sum_file_stats_saturates_instead_of_wrapping() {
    let files = vec![
        stat_file(
            "a.rs",
            FileStat::Lines {
                added: u32::MAX,
                removed: 1,
            },
        ),
        stat_file(
            "b.rs",
            FileStat::Lines {
                added: 5,
                removed: u32::MAX,
            },
        ),
    ];
    assert_eq!(
        sum_file_stats(&files),
        FileStat::Lines {
            added: u32::MAX,
            removed: u32::MAX,
        }
    );
}

#[test]
fn revision_has_file_finds_a_manifest_that_the_checkout_does_not() {
    let temp = temp_git();
    init_repo(&temp);
    fs::create_dir_all(temp.join("Sources")).unwrap();
    fs::write(temp.join("Sources/App.swift"), "func ping() {}\n").unwrap();
    git(&temp, &["add", "."]);
    git(&temp, &["commit", "-m", "base"]);
    git(&temp, &["checkout", "-b", "feature"]);
    fs::write(temp.join("Package.swift"), "// swift-tools-version: 6.1\n").unwrap();
    fs::create_dir_all(temp.join("Packages/Foo/.build")).unwrap();
    fs::write(
        temp.join("Packages/Foo/.build/Package.swift"),
        "// generated\n",
    )
    .unwrap();
    git(
        &temp,
        &[
            "add",
            "-f",
            "Package.swift",
            "Packages/Foo/.build/Package.swift",
        ],
    );
    git(&temp, &["commit", "-m", "package"]);
    git(&temp, &["checkout", "main"]);

    let skip = |name: &str| name == ".build" || name == ".git";
    assert!(!temp.join("Package.swift").is_file());
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let names = ["Package.swift", "App.swift"];
    for (rev, rank) in [("main", 1), ("feature", 0)] {
        assert_eq!(
            super::revision_file(&temp, rev, &names, skip, &cancel),
            Some(names[rank])
        );
        assert_eq!(
            super::cli::revision_file(&temp, rev, &names, skip, &cancel).unwrap(),
            rank
        );
    }
    assert_eq!(
        super::revision_file(&temp, "feature", &["compile_commands.json"], skip, &cancel),
        None
    );
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        super::revision_file(&temp, "feature", &names, skip, &cancel),
        None
    );
}
