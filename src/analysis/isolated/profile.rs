//! Docker reads the profile locally. The Windows Podman client passes a
//! filename to its Linux machine, which need not share the user's TEMP.
use super::{Runtime, exchange, machine};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::atomic::AtomicBool;

const POLICY: &[u8] = include_bytes!("../../../packaging/analysis/seccomp.json");
const PREFIX: &str = "/tmp/reviewable-seccomp.";
// Only the bundled policy goes over stdin. No project data or user paths
// become part of the machine command.
const INSTALL: &str = r#"set -eu; test "$(id -u)" != 0; umask 077; p=$(mktemp /tmp/reviewable-seccomp.XXXXXXXXXXXX); trap 'rm -f -- "$p"' EXIT; cat > "$p"; sha256sum "$p"; trap - EXIT"#;

fn policy_hash() -> String {
    use std::fmt::Write as _;
    let mut hash = String::with_capacity(64);
    for byte in Sha256::digest(POLICY) {
        let _ = write!(hash, "{byte:02x}");
    }
    hash
}

fn machine_path(reply: &[u8]) -> Option<&str> {
    let (hash, path) = std::str::from_utf8(reply)
        .ok()?
        .trim_end()
        .split_once("  ")?;
    let suffix = path.strip_prefix(PREFIX)?;
    (suffix.len() == 12
        && suffix.bytes().all(|c| c.is_ascii_alphanumeric())
        && hash == policy_hash())
    .then_some(path)
}

pub(super) fn ssh_command(runtime: &Runtime, command: &str) -> Option<std::process::Command> {
    let selected = runtime.machine.as_ref()?;
    let mut cmd = runtime.base_command();
    cmd.args([
        "machine",
        "ssh",
        "--username",
        &selected.user,
        &selected.name,
        command,
    ]);
    Some(cmd)
}

fn machine(
    runtime: &Runtime,
    command: &str,
    input: Vec<u8>,
    log: &dyn Fn(&str),
) -> Option<Vec<u8>> {
    // Machine SSH resolves names internally. Recheck immediately before
    // staging and removal, including port, identity, user and socket.
    let selected = runtime.machine.as_ref()?;
    if !machine::list(runtime, &AtomicBool::new(false), log)
        .ok()?
        .contains(selected)
    {
        log("Podman machine changed since discovery. Refusing SSH.");
        return None;
    }
    let checked = format!(r#"test "$(id -u)" = {} || exit 1; {command}"#, selected.uid);
    exchange(
        &mut ssh_command(runtime, &checked)?,
        input,
        256,
        15,
        &AtomicBool::new(false),
        log,
    )
}

pub(super) fn with_profile<T>(
    runtime: &Runtime,
    log: &dyn Fn(&str),
    run: impl FnOnce(&Path) -> Result<Option<T>, &'static str>,
) -> Result<Option<T>, &'static str> {
    if runtime.machine.is_some() {
        log("Installing the seccomp profile in the local Podman machine.");
        let Some(reply) = machine(runtime, INSTALL, POLICY.to_vec(), log) else {
            log(
                "Cannot stage seccomp in Podman Machine. Check Windows OpenSSH and the rootless machine.",
            );
            // No container has been created. Local Docker can still be tried.
            return Ok(None);
        };
        let path =
            machine_path(&reply).ok_or("Cannot verify the Podman machine seccomp profile.")?;
        let result = run(Path::new(path));
        // The only variable part is a validated alphanumeric mktemp suffix.
        if machine(runtime, &format!("rm -f -- {path}"), vec![], log).is_none() {
            log("Could not remove the temporary seccomp profile from Podman Machine.");
        }
        return result;
    }
    let temp = tempfile::tempdir().map_err(|_| "Cannot create seccomp directory.")?;
    let profile = std::path::absolute(temp.path().join("seccomp.json"))
        .map_err(|_| "Cannot resolve the local seccomp profile path.")?;
    std::fs::write(&profile, POLICY).map_err(|_| "Cannot install seccomp profile.")?;
    run(&profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_ssh_never_uses_the_default_user() {
        let mut runtime = Runtime {
            engine: super::super::Engine::Podman,
            binary: std::env::current_exe().unwrap(),
            endpoint: String::new(),
            #[cfg(windows)]
            _executable: None,
            machine: None,
        };
        assert!(ssh_command(&runtime, INSTALL).is_none());
        runtime.machine = Some(machine::fixture());
        let cmd = ssh_command(&runtime, INSTALL).unwrap();
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            [
                "machine",
                "ssh",
                "--username",
                "user",
                "reviewable-test",
                INSTALL
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn machine_refuses_root_even_with_an_explicit_user() {
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("id() {{ echo 0; }}\n{INSTALL}")])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(output.stdout, b"");
    }

    #[cfg(unix)]
    #[test]
    fn machine_stages_the_exact_policy_and_cleans_up_on_worker_error() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("podman");
        std::fs::write(
            &binary,
            r#"#!/bin/sh
if test "$1 $2" = 'machine list'; then
    printf '%s\n' '[{"Name":"reviewable-test","Running":true,"RemoteUsername":"user","Port":53298,"IdentityPath":"C:\\Users\\dev\\machine"}]'
    exit 0
fi
if test "$1 $2 $3" = 'system connection list'; then
    printf '%s\n' '[{"Name":"reviewable-test","Identity":"C:\\Users\\dev\\machine","IsMachine":true,"URI":"ssh://user@127.0.0.1:53298/run/user/1000/podman/podman.sock"}]'
    exit 0
fi
# The machine defaults to root even though the named connection is rootless.
test "$1 $2 $3 $4 $5" = 'machine ssh --username user reviewable-test' || exit 255
# Simulate the non-root VM user on CI runners that run tests as root.
exec /bin/sh -c 'id() { echo 1000; }
'"$6"
"#,
        )
        .unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut runtime = Runtime {
            engine: super::super::Engine::Podman,
            binary,
            endpoint: String::new(),
            machine: Some(machine::fixture()),
        };
        let mut staged = None;
        let result = with_profile(&runtime, &|_| {}, |path| {
            assert_eq!(std::fs::read(path).unwrap(), POLICY);
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o077,
                0
            );
            staged = Some(path.to_owned());
            Err::<Option<()>, _>("worker error")
        });
        assert_eq!(result, Err("worker error"));
        assert!(!staged.unwrap().exists());
        // A reused machine name with different SSH metadata must never
        // receive the policy or run a worker.
        runtime.machine.as_mut().unwrap().identity = r"C:\other\machine".into();
        assert_eq!(
            with_profile::<()>(&runtime, &|_| {}, |_| panic!("machine changed")),
            Ok(None)
        );
    }

    #[test]
    fn unavailable_machine_never_launches_without_a_policy() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = Runtime {
            engine: super::super::Engine::Podman,
            binary: dir.path().join("missing"),
            endpoint: String::new(),
            #[cfg(windows)]
            _executable: None,
            machine: Some(machine::fixture()),
        };
        let result = with_profile::<()>(&runtime, &|_| {}, |_| panic!("must not launch"));
        assert_eq!(result, Ok(None));
    }

    #[test]
    fn machine_reply_must_match_bundled_policy_and_private_path() {
        let path = format!("{PREFIX}A1234567890z");
        let reply = format!("{}  {path}\r\n", policy_hash());
        assert_eq!(machine_path(reply.as_bytes()), Some(path.as_str()));
        for bad in [
            reply.replace("A123", "A;23"),
            reply.replace(PREFIX, "/other/"),
            format!("0{reply}"),
            reply.replace("A123", "../x"),
        ] {
            assert!(machine_path(bad.as_bytes()).is_none());
        }
    }
}
