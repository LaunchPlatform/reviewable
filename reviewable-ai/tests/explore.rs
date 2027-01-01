//! Scope enforcement, malformed citations, selection limits and late cancellation.
use reviewable_ai::explore::{MAX_SOURCE, Match, Revision, Scope, Side, Snapshot};
use reviewable_ai::{CliModelChoice, CliProvider};
use std::sync::atomic::{AtomicBool, Ordering};

fn scope() -> Scope {
    Scope {
        root: std::env::temp_dir().join("review-fixture"),
        revision: Revision::Frozen(7),
        side: Side::Review,
        choice: CliModelChoice {
            provider: CliProvider::Codex,
            account: "local-test".into(),
            model: "model-a".into(),
        },
    }
}

#[test]
fn stale_choices_and_revoked_paths_cannot_resolve_citations() {
    let cancel = AtomicBool::new(false);
    let snap = Snapshot::capture(scope(), &["src/lib.rs"], &cancel, |_, _| {
        Some("let caller = 2;\ncall();\n".into())
    })
    .unwrap();
    let hits = snap
        .search(&scope(), "call", Match::Identifier, &cancel)
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].line(), 2);
    assert_eq!(hits[0].text(), "call();");
    for (path, line) in [
        ("src/lib.rs", 0),
        ("src/lib.rs", 3),
        ("lib.rs", 1),
        ("src/../src/lib.rs", 1),
    ] {
        assert!(
            snap.cite(&scope(), path, line).is_err(),
            "accepted {path}:{line}"
        );
    }
    let changes: [fn(&mut Scope); 6] = [
        |s| s.root.push("other"),
        |s| s.revision = Revision::Frozen(8),
        |s| s.side = Side::Before,
        |s| s.choice.provider = CliProvider::GrokBuild,
        |s| s.choice.account = "other".into(),
        |s| s.choice.model = "other".into(),
    ];
    for change in changes {
        let mut active = scope();
        change(&mut active);
        assert!(snap.read(&active, "src/lib.rs").is_err(), "stale content");
        assert!(snap.paths(&active).is_err(), "stale paths");
        assert!(
            snap.cite(&active, "src/lib.rs", 1).is_err(),
            "stale citation"
        );
        assert!(
            snap.search(&active, "call", Match::Text, &cancel).is_err(),
            "stale search"
        );
    }
}

#[test]
fn deny_unsafe_requests_before_opening_any_target() {
    let cancel = AtomicBool::new(false);
    for path in [
        "../x.rs",
        "/etc/x.rs",
        "C:/x.rs",
        "a\\b.rs",
        ".git/x.rs",
        "a//b.rs",
        ".env",
        "credentials.py",
        "secret.rs",
        "AGENTS.md",
    ] {
        assert!(
            Snapshot::capture(scope(), &[path], &cancel, |_, _| panic!("opened {path}")).is_err()
        );
    }
    for content in [
        "source\0binary".into(),
        "-----BEGIN PRIVATE KEY-----".into(),
        "x".repeat(MAX_SOURCE + 1),
    ] {
        assert!(
            Snapshot::capture(scope(), &["a.rs"], &cancel, |_, _| Some(content.clone())).is_err()
        );
    }
}

#[test]
fn bound_search_and_discard_cancelled_work() {
    let cancel = AtomicBool::new(false);
    let snapshot = Snapshot::capture(scope(), &["a.rs"], &cancel, |_, _| {
        Some("call()\n".repeat(500))
    })
    .unwrap();
    let hits = snapshot
        .search(&scope(), "call", Match::Text, &cancel)
        .unwrap();
    assert_eq!(hits.len(), 64);
    assert!(
        Snapshot::capture(scope(), &["b.rs"], &cancel, |_, _| {
            cancel.store(true, Ordering::Relaxed);
            Some("source".into())
        })
        .is_err()
    );
    assert!(
        snapshot
            .search(&scope(), "call", Match::Text, &cancel)
            .is_err()
    );
}
