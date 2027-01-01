use super::{CANCELLED, FRAME, INVALID, LAUNCH, LIMIT, Process, STOPPED, TIMEOUT};
use crate::Agent;
use serde_json::json;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn fake(body: &str) -> Process {
    retained_fake(body).0
}

fn retained_fake(body: &str) -> (Process, tempfile::TempDir) {
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .expect("fixture directory");
    let repo = dir.path().join("repo");
    fs::create_dir(&repo).expect("synthetic repository");
    let path = dir.path().join("fake");
    fs::write(
        &path,
        format!(
            r#"#!/bin/sh
PATH=$PATH:/run/current-system/sw/bin
set -eu
read -r init
echo '{{"method":"ready"}}'
{body}
"#
        ),
    )
    .expect("write fake CLI");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).expect("mark executable");
    let cancel = AtomicBool::new(false);
    let mut child = Process::launch(Agent::Codex, &path, &repo, &cancel).expect("start fixture");
    child.deadline = Instant::now() + Duration::from_secs(5);
    // Keep the script on disk until its interpreter has opened it.
    child
        .send(&json!({"id": 1, "method":"initialize"}), &cancel)
        .expect("send initialize");
    assert_eq!(
        child.receive(&cancel).expect("read fixture handshake")["method"],
        "ready",
        "fixture handshake"
    );
    (child, dir)
}

#[test]
fn refuses_repo_entry_points_and_symlink_targets() {
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let file = repo.join("fake");
    fs::write(&file, "#!/bin/sh\nexit 0").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    let link = dir.path().join("link");
    symlink(&file, &link).unwrap();
    let external = dir.path().join("external");
    fs::copy(&file, &external).unwrap();
    symlink(&external, repo.join("out")).unwrap();
    let alias = dir.path().join("alias");
    symlink(&repo, &alias).unwrap();
    for path in [file.as_path(), &link, Path::new("fake"), &alias.join("out")] {
        assert_eq!(
            Process::launch(Agent::Codex, path, &repo, &AtomicBool::new(false)).unwrap_err(),
            LAUNCH
        );
    }
}

#[test]
fn isolated_home_no_parent_environment_and_denied_client_requests() {
    let mut child = fake(
        r#"
        [ "$1" = app-server ]
        [ "$HOME" = "$PWD" ]
        [ "$CODEX_HOME" = "$HOME" ]
        [ -z "${CARGO_MANIFEST_DIR-}" ]
        printf '%s\n' '{"jsonrpc":"2.0","id":"approval","method":"item/commandExecution/requestApproval","params":{"secret":"private"}}'
        read -r reply
        printf '{"id":1,"result":%s}\n' "$reply"
    "#,
    );
    assert_eq!(
        child.directory().metadata().unwrap().permissions().mode() & 0o077,
        0
    );
    let value = child.receive(&AtomicBool::new(false)).unwrap();
    assert_eq!(value["result"]["id"], "approval");
    assert_eq!(value["result"]["error"]["code"], -32601);
    assert!(!value.to_string().contains("private"));
}

#[test]
fn malformed_oversized_partial_and_crashed_sessions_fail_closed() {
    for (script, reason) in [
        ("echo private", INVALID),
        ("echo '{}'", INVALID),
        ("printf '%1048576s' x", LIMIT),
        (r#"printf '{"id":1,"result":"private"}'"#, STOPPED),
        ("echo private >&2; exit 1", STOPPED),
    ] {
        let mut child = fake(script);
        let cancel = AtomicBool::new(false);
        assert_eq!(child.receive(&cancel), Err(reason));
        assert_eq!(child.receive(&cancel), Err(reason));
    }
}

#[test]
fn hung_agent_times_out_during_read_and_write() {
    for write in [false, true] {
        let mut child = fake("sleep 30");
        child.deadline = Instant::now() + Duration::from_millis(100);
        let cancel = AtomicBool::new(false);
        if write {
            assert_eq!(
                child.send(&json!({"input":"x".repeat(FRAME - 64)}), &cancel),
                Err(TIMEOUT)
            );
        } else {
            assert_eq!(child.receive(&cancel), Err(TIMEOUT));
        }
    }
}

#[test]
fn checkout_conflict_preempts_stalled_protocol_io() {
    for write in [false, true] {
        let (mut child, installation) = retained_fake("sleep 30");
        let checkout = child.paths.checkout.clone();
        let unrelated = installation.path().join("other");
        fs::create_dir(&unrelated).unwrap();
        checkout.update(Some(&unrelated));
        child.paths.check().expect("unrelated checkout is safe");
        let home = child.directory().to_owned();
        let cancel = AtomicBool::new(false);
        child.deadline = Instant::now() + Duration::from_secs(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(75));
                checkout.update(Some(&home));
            });
            if write {
                assert_eq!(
                    child.send(&json!({"input":"x".repeat(FRAME - 64)}), &cancel),
                    Err(LAUNCH)
                );
            } else {
                assert_eq!(child.receive(&cancel), Err(LAUNCH));
            }
        });
        assert!(child.child.id().is_none());
    }
}

#[test]
fn cancellation_preempts_partial_reads_and_late_events() {
    let mut child = fake(r#"printf '{"method":"late"'; sleep 30"#);
    let cancel = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(50));
            cancel.store(true, Ordering::Relaxed);
        });
        assert_eq!(child.receive(&cancel), Err(CANCELLED));
    });
    assert_eq!(child.receive(&AtomicBool::new(false)), Err(CANCELLED));
    child.interrupt(&json!({"method":"turn/interrupt"}));
    assert!(child.child.id().is_none());
}

#[test]
fn fatal_errors_reap_the_agent_before_returning() {
    let cancel = AtomicBool::new(false);
    for (script, expected) in [("echo invalid; sleep 30", INVALID), ("sleep 30", TIMEOUT)] {
        let mut child = fake(script);
        if expected == TIMEOUT {
            child.deadline = Instant::now() + Duration::from_millis(100);
        }
        assert_eq!(child.receive(&cancel), Err(expected));
        assert!(
            child.child.id().is_none(),
            "agent retained after {expected}"
        );
        assert_eq!(child.receive(&cancel), Err(expected));
    }
}

#[test]
fn malformed_rpc_envelopes_never_reach_adapters() {
    for frame in [
        r#"{"id":1,"error":null}"#,
        r#"{"id":1,"error":{"code":1}}"#,
        r#"{"method":"ready","params":"invalid"}"#,
    ] {
        let mut child = fake(&format!("echo '{frame}'"));
        assert_eq!(child.receive(&AtomicBool::new(false)), Err(INVALID));
    }
}

#[test]
fn isolated_protocol_checks_do_not_send_prompts() {
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .expect("fixture directory");
    let repo = dir.path().join("repo");
    fs::create_dir(&repo).expect("checkout");
    let cancel = AtomicBool::new(false);
    for (agent, args, result) in [
        (
            Agent::Codex,
            "app-server",
            format!(
                r#"{{"codexHome":"$HOME","userAgent":"reviewable/{} (test)"}}"#,
                "0.180.0"
            ),
        ),
        (
            Agent::GrokBuild,
            "agent --no-leader --agent-profile reviewable.md stdio",
            r#"{"protocolVersion":1,"agentCapabilities":{}}"#.to_owned(),
        ),
    ] {
        let path = dir.path().join("cli");
        let script = format!(
            r#"#!/bin/sh
PATH=$PATH:/run/current-system/sw/bin
set -eu
test "$*" = "{args}"
test "$PWD" = "$HOME"
read -r init
case "$init" in *'"method":"initialize"'*) ;; *) exit 1 ;; esac
cat <<END
{{"jsonrpc":"2.0","id":1,"result":{result}}}
END
read -r next
"#
        );
        fs::write(&path, script).expect("fixture");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).expect("execute");
        let child = Process::launch(agent, &path, &repo, &cancel).expect("launch");
        let home = child.directory().to_owned();
        match agent {
            Agent::Codex => drop(crate::codex::Codex::probe(child, &cancel).expect("App Server")),
            Agent::GrokBuild => crate::grok::probe(child, &cancel).expect("ACP"),
        }
        assert!(!home.exists());
    }
}

#[test]
fn nix_codex_finds_its_packaged_sandbox_without_inheriting_path() {
    let store = tempfile::tempdir().unwrap();
    let package = store.path().join("hash-codex");
    let resources = package.join("codex-resources");
    fs::create_dir_all(&resources).unwrap();
    let binary = package.join("bin/codex");
    let path = |agent| super::agent_path(agent, &binary, store.path());
    assert_eq!(path(Agent::Codex), "/usr/bin:/bin");
    fs::write(resources.join("bwrap"), b"fixture").unwrap();
    assert_eq!(
        std::env::split_paths(&path(Agent::Codex)).collect::<Vec<_>>(),
        [resources.clone(), "/usr/bin".into(), "/bin".into()]
    );
    assert_eq!(path(Agent::GrokBuild), "/usr/bin:/bin");
    assert_eq!(
        super::agent_path(Agent::Codex, &binary, Path::new("/nix/store")),
        "/usr/bin:/bin"
    );
    fs::remove_file(resources.join("bwrap")).unwrap();
    let tools = store.path().join("hash-bubblewrap/bin");
    fs::create_dir_all(&tools).unwrap();
    fs::write(tools.join("bwrap"), b"fixture").unwrap();
    symlink(tools.join("bwrap"), resources.join("bwrap")).unwrap();
    assert_eq!(
        std::env::split_paths(&path(Agent::Codex)).next(),
        Some(tools)
    );
    fs::remove_file(resources.join("bwrap")).unwrap();
    symlink("/bin/sh", resources.join("bwrap")).unwrap();
    assert_eq!(path(Agent::Codex), "/usr/bin:/bin");
}

#[test]
fn shutdown_waits_for_detached_worker_to_remove_private_home() {
    let process = fake("read -r request");
    let home = process.directory().to_owned();
    fs::write(home.join("auth.json"), "synthetic").unwrap();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(40));
        drop(process);
    });
    super::wait_for_cleanup();
    assert!(!home.exists(), "private home outlived shutdown");
}
