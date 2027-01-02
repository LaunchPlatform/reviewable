use super::*;
use std::{
    collections::HashMap,
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
};

#[derive(Clone, Default)]
struct Memory(Arc<Mutex<HashMap<String, String>>>, &'static str);
impl Vault for Memory {
    fn prefix(&self) -> &'static str {
        self.1
    }

    fn read(&self, id: &str) -> Result<String> {
        self.0
            .lock()
            .expect("fixture vault")
            .get(id)
            .cloned()
            .ok_or(UNAVAILABLE)
    }
    fn put(&self, id: &str, value: &str) -> Result<()> {
        self.0
            .lock()
            .expect("fixture vault")
            .insert(id.into(), value.into());
        Ok(())
    }
    fn remove(&self, id: &str) -> Result<()> {
        self.0.lock().expect("fixture vault").remove(id);
        Ok(())
    }
}

#[test]
fn checkout_opened_during_keyring_prompt_cannot_receive_a_login_reference() {
    struct Prompt(Memory, Checkout, PathBuf);
    impl Vault for Prompt {
        fn read(&self, id: &str) -> Result<String> {
            self.0.read(id)
        }
        fn put(&self, id: &str, value: &str) -> Result<()> {
            self.1.update(Some(&self.2));
            self.0.put(id, value)
        }
        fn remove(&self, id: &str) -> Result<()> {
            self.0.remove(id)
        }
    }
    let temp = tempfile::tempdir_in("/tmp").unwrap();
    let dir = temp.path().join("prefs");
    let cli = temp.path().join("codex");
    fs::write(&cli, "fixture").unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let root = Checkout::default();
    let cancel = AtomicBool::new(false);
    let inspected = Installation::inspect(CliProvider::Codex, cli, &root).unwrap();
    super::super::save(&dir, &inspected, &root, &cancel).unwrap();
    let memory = Memory::default();
    let mut login = Login {
        dir: dir.clone(),
        root: root.clone(),
        record: Record::from(&inspected),
        vault: Box::new(Prompt(memory.clone(), root.clone(), dir.clone())),
        previous: None,
    };
    fs::write(temp.path().join("auth.json"), "fixture").unwrap();
    assert!(login.sync(temp.path(), "fixture", &cancel).is_err());
    root.update(None);
    assert!(
        load(&dir, &root, CliProvider::Codex)
            .unwrap()
            .login
            .is_none()
    );
    assert!(memory.0.lock().unwrap().is_empty());
}

// A second browser login would send account/login/start where the fixture
// requires account/read. Carrying over the first home would leave config.toml.
#[test]
fn restart_revalidates_the_account_and_restores_only_auth() {
    exercise("normal");
}

#[test]
fn revoked_during_discovery() {
    exercise("revoke");
}

#[test]
fn rotation_survives_failed_catalog() {
    exercise("offline");
}

#[test]
fn changed_account_cannot_overwrite_saved_auth() {
    exercise("switch");
}

#[test]
fn unchanged_login_migrates_and_old_handle_can_retry_and_remove() {
    exercise("migrate");
}

#[test]
fn concurrent_reconnects_keep_independent_sessions() {
    exercise("concurrent");
}

fn check_concurrent_reconnects(
    restart: impl Fn() -> Result<Connection> + Sync,
    vault: &Memory,
    id: &str,
    original: &str,
    cancel: &AtomicBool,
) {
    let start = std::sync::Barrier::new(2);
    let (one, two) = std::thread::scope(|scope| {
        let connect = || {
            start.wait();
            restart().expect("reconnect")
        };
        let other = scope.spawn(connect);
        (connect(), other.join().expect("worker"))
    });
    drop(one);
    assert_eq!(
        two.answer("example", "hello", cancel, |_| {})
            .expect("second session"),
        "answer",
        "closing one session affected the other"
    );
    assert_eq!(
        vault.read(id).expect("unchanged login"),
        original,
        "reconnect rewrote auth"
    );
}

fn saved_reference(dir: &Path, root: &Checkout) -> String {
    let approval = fs::read_to_string(dir.join("codex.json")).expect("read approval");
    assert!(
        !approval.contains("fixture"),
        "credentials leaked into approval"
    );
    load(dir, root, CliProvider::Codex)
        .expect("approval")
        .login
        .expect("keyring reference")
}

fn exercise(scenario: &str) {
    let temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .expect("fixture directory");
    let root = Checkout::default();
    let dir = temp.path().join("prefs");
    let cli = temp.path().join("codex");
    write_cli(scenario, temp.path(), &dir, &cli);
    let cancel = AtomicBool::new(false);
    let inspected = Installation::inspect(CliProvider::Codex, cli.clone(), &root).expect("inspect");
    let approved = super::super::save(&dir, &inspected, &root, &cancel).expect("remember");
    let vault = Memory::default();
    assert!(
        load(&dir, &root, CliProvider::Codex)
            .expect("saved approval")
            .login
            .is_none(),
        "no login before sign-in"
    );
    let login = Login {
        dir: dir.clone(),
        root: root.clone(),
        record: Record::from(&approved),
        vault: Box::new(vault.clone()),
        previous: None,
    };
    let first = Connection::start(
        approved.launch(&root, &cancel).expect("launch"),
        &cancel,
        Some(login),
        |_| Ok(()),
    )
    .expect("sign in");
    assert!(first.saved_login(), "initial login persisted");

    let id = &saved_reference(&dir, &root);
    let mut vault = vault;
    if scenario == "migrate" {
        vault.1 = "new:";
    }
    let restart = || restore(dir.clone(), &root, &cancel, Box::new(vault.clone()), id);
    let original = vault.read(id).expect("keyring entry");
    if scenario == "switch" {
        assert!(first.refresh(&cancel).is_err(), "changed account accepted");
        assert!(
            vault.read(id).expect("preserved login") == original,
            "other account replaced saved credential"
        );
        return;
    }
    drop(first);
    if scenario == "concurrent" {
        check_concurrent_reconnects(restart, &vault, id, &original, &cancel);
        return;
    }
    clear(&dir, &root, &vault, "older-window").expect("stale disconnect");
    assert!(vault.read(id).is_ok(), "stale window revoked new login");
    vault
        .put(id, &original.replace("fixture\\\"", "other\\\""))
        .expect("simulate changed account");
    assert_eq!(
        restart().expect_err("different account was accepted"),
        "Codex returned a different user or workspace than the saved login.",
        "compare identities after processing startup notifications"
    );
    vault.put(id, &original).expect("reset account");
    if scenario == "migrate" {
        let migrated = restart().expect("migrate");
        let updated = vault.write_id(id);
        assert!(vault.read(id).is_err(), "legacy entry still present");
        assert_eq!(
            load(&dir, &root, CliProvider::Codex)
                .expect("migrated approval")
                .login
                .as_ref(),
            Some(&updated),
            "approval still points at legacy storage"
        );
        assert!(
            vault
                .read(&updated)
                .expect("new entry")
                .contains("fixture-token"),
            "lost the original token"
        );
        // Simulate interruption between publishing the new reference and
        // deleting the old credential. Sign-out must clean up both copies.
        vault
            .put(id, &original)
            .expect("legacy cleanup interrupted");
        drop(migrated);
        drop(restart().expect("retry using the original reference"));
        clear(&dir, &root, &vault, &updated).expect("disconnect after migration");
        assert!(vault.read(id).is_err(), "legacy copy survived disconnect");
        assert!(
            vault.read(&updated).is_err(),
            "migrated entry survived disconnect"
        );
        assert!(
            load(&dir, &root, CliProvider::Codex)
                .expect("approval after disconnect")
                .login
                .is_none(),
            "reference survived disconnect"
        );
        return;
    }
    if scenario != "normal" {
        fs::write(temp.path().join("flag"), "").expect("simulate failure");
        assert!(restart().is_err(), "stale restore published a connection");
        if scenario == "offline" {
            assert!(
                vault.read(id).expect("saved secret").contains("rotated"),
                "lost token on failed discovery"
            );
        }
        return;
    }
    let restored = restart().expect("restore");
    assert_eq!(restored.capabilities().models, ["example"], "live catalog");
    assert_eq!(
        restored
            .answer("example", "hello", &cancel, |_| {})
            .expect("restored turn"),
        "answer",
        "answer from original account"
    );
    assert!(
        vault.read(id).expect("rotated entry").contains("rotated"),
        "rotation missing"
    );
    fs::write(cli, "replacement").expect("replace executable");
    assert_eq!(
        restart().expect_err("replaced executable"),
        CHANGED,
        "rejected executable change"
    );
    clear(&dir, &root, &vault, id).expect("disconnect");
    assert!(restart().is_err(), "revoked login restored");
    assert!(vault.read(id).is_err(), "entry survived disconnect");
    assert_eq!(
        restored
            .answer("example", "again", &cancel, |_| {})
            .expect("other window"),
        "answer",
        "other window stayed connected"
    );
    assert!(!restored.saved_login(), "reported saving revoked login");
    assert!(vault.read(id).is_err(), "late write resurrected login");
}

fn write_cli(scenario: &str, base: &Path, dir: &Path, cli: &Path) {
    let script = crate::connection::tests::CODEX
        .replace(
            "read -r login",
            r#"
test ! -e config.toml
touch config.toml
if test -f auth.json; then
  test "$(cat auth.json)" = 'fixture-token'
  echo '{"method":"account/updated","params":{"authMode":"chatgpt","planType":"pro"}}'
  echo '{"method":"account/rateLimits/updated"}'
  echo 'rotated' > auth.json
  id=1
else
  printf 'fixture-token' > auth.json
  read -r login"#,
        )
        .replace("id=2\nreply", "id=2\nfi\nreply");
    let script = script.replace(
        "  reply model/list",
        &format!(
            r"
  if test -e '{flag}'; then
    case {scenario} in
      revoke) rm '{approval}';;
      offline) exit 1;;
    esac
  fi
  reply model/list",
            flag = base.join("flag").display(),
            approval = dir.join("codex.json").display()
        ),
    );
    let script = if matches!(scenario, "migrate" | "concurrent") {
        script.replace("echo 'rotated' > auth.json", ":")
    } else if scenario == "switch" {
        script
            .replace(
                "  reply account/read",
                r#"
  user=fixture
  if test "$n" = 1; then
    user=other
  fi
  reply account/read"#,
            )
            .replace(
                "  read -r request",
                "  read -r request\n  if test \"$n\" = 1; then echo unrelated > auth.json; fi",
            )
            .replace(r#""userId":"fixture""#, r#""userId":"'"$user"'""#)
    } else {
        script
    };
    fs::write(
        cli,
        format!("#!/bin/sh\nset -eu\nPATH=$PATH:/run/current-system/sw/bin\n{script}"),
    )
    .expect("fake codex");
    fs::set_permissions(cli, fs::Permissions::from_mode(0o700)).expect("executable");
}

// A failed write (e.g. Credential Manager rejecting an oversized login)
// must leave the previous reference usable for a retry or sign-out.
#[test]
fn failed_save_does_not_publish_a_phantom_login() {
    struct Full;
    impl Vault for Full {
        fn read(&self, _: &str) -> Result<String> {
            Err(UNAVAILABLE)
        }
        fn put(&self, _: &str, _: &str) -> Result<()> {
            Err(UNAVAILABLE)
        }
        fn remove(&self, _: &str) -> Result<()> {
            unreachable!()
        }
    }
    let temp = tempfile::tempdir_in("/tmp").unwrap();
    let dir = temp.path().join("prefs");
    let cli = temp.path().join("codex");
    fs::write(&cli, "fixture").unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let root = Checkout::default();
    let cancel = AtomicBool::new(false);
    let inspected = Installation::inspect(CliProvider::Codex, cli, &root).unwrap();
    super::super::save(&dir, &inspected, &root, &cancel).unwrap();
    let mut login = Login {
        dir: dir.clone(),
        root: root.clone(),
        record: Record::from(&inspected),
        vault: Box::new(Full),
        previous: None,
    };
    fs::write(temp.path().join("auth.json"), "fixture".repeat(1024)).unwrap();
    assert_eq!(
        login.sync(temp.path(), "fixture", &cancel),
        Err(UNAVAILABLE)
    );
    assert!(login.reference().is_none());
    assert!(
        load(&dir, &root, CliProvider::Codex)
            .unwrap()
            .login
            .is_none()
    );
}
