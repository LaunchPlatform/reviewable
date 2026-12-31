use super::*;
use std::{
    collections::HashMap,
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
};

#[derive(Clone, Default)]
struct Memory(Arc<Mutex<HashMap<String, String>>>);
impl Vault for Memory {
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

// A second browser login would send account/login/start where the fixture
// requires account/read. Carrying over the first home would leave config.toml.
#[test]
fn restart_revalidates_the_account_and_restores_only_auth() {
    let temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .unwrap();
    let root = temp.path().join("repo");
    let dir = temp.path().join("prefs");
    let cli = temp.path().join("codex");
    fs::create_dir(&root).unwrap();
    let script = crate::connection::tests::CODEX
        .replace(
            "read -r login",
            r#"
test ! -e config.toml
touch config.toml
if test -f auth.json; then
  test "$(cat auth.json)" = 'fixture-token'
  echo 'rotated' > auth.json
  id=1
else
  printf 'fixture-token' > auth.json
  read -r login"#,
        )
        .replace("id=2\nreply", "id=2\nfi\nreply");
    fs::write(
        &cli,
        format!("#!/bin/sh\nset -eu\nPATH=$PATH:/run/current-system/sw/bin\n{script}"),
    )
    .unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let cancel = AtomicBool::new(false);
    let inspected = Installation::inspect(Agent::Codex, cli.clone(), &root).unwrap();
    let approved = super::super::save(&dir, &inspected, &root, &cancel).unwrap();
    let vault = Memory::default();
    let restart = || restore(dir.clone(), &root, &cancel, Box::new(vault.clone()));
    assert!(restart().unwrap().is_none());
    let login = Login {
        dir: dir.clone(),
        root: root.clone(),
        record: Record::from(&approved),
        vault: Box::new(vault.clone()),
        previous: None,
    };
    let first = Connection::start(
        approved.launch(&root, &cancel).unwrap(),
        &cancel,
        Some(login),
        |_| Ok(()),
    )
    .unwrap();
    assert!(first.saved_login());
    drop(first);
    let approval = fs::read_to_string(dir.join("codex.json")).unwrap();
    assert!(!approval.contains("fixture"));
    let record = load(&dir, &root, Agent::Codex).unwrap();
    let id = record.login.as_ref().unwrap();
    let original = vault.read(id).unwrap();
    vault
        .put(id, &original.replace("fixture\\\"", "other\\\""))
        .unwrap();
    assert!(restart().is_err(), "different account was accepted");
    vault.put(id, &original).unwrap();
    let restored = restart().unwrap().unwrap();
    assert_eq!(restored.capabilities().models, ["example"]);
    assert_eq!(
        restored
            .answer("example", "hello", &cancel, |_| {})
            .unwrap(),
        "answer"
    );
    assert!(vault.read(id).unwrap().contains("rotated"));
    fs::write(cli, "replacement").unwrap();
    assert_eq!(restart().unwrap_err(), CHANGED);
    clear(&dir, &root, &vault).unwrap();
    assert!(restart().unwrap().is_none());
    assert!(vault.read(id).is_err());
    assert_eq!(
        restored
            .answer("example", "again", &cancel, |_| {})
            .unwrap(),
        "answer"
    );
    assert!(!restored.saved_login());
    assert!(vault.read(id).is_err());
}
