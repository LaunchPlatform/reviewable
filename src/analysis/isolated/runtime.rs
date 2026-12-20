//! Probe local engines without project data or an inherited remote context.
use super::{Engine, Runtime, exchange};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

#[cfg(windows)]
const PODMAN: &[&str] = &[r"C:\Program Files\RedHat\Podman\podman.exe"];
#[cfg(windows)]
const DOCKER: &[&str] = &[r"C:\Program Files\Docker\Docker\resources\bin\docker.exe"];
#[cfg(target_os = "macos")]
const PODMAN: &[&str] = &[
    "/opt/podman/bin/podman",
    "/opt/homebrew/bin/podman",
    "/usr/local/bin/podman",
];
#[cfg(target_os = "macos")]
const DOCKER: &[&str] = &[
    "/Applications/Docker.app/Contents/Resources/bin/docker",
    "/usr/local/bin/docker",
];
#[cfg(not(any(windows, target_os = "macos")))]
const PODMAN: &[&str] = &["/usr/bin/podman", "/usr/local/bin/podman"];
#[cfg(not(any(windows, target_os = "macos")))]
const DOCKER: &[&str] = &["/usr/bin/docker", "/usr/local/bin/docker"];

pub(super) const MACHINE: &str = "podman-machine-default";

#[cfg(any(windows, test))]
fn windows_endpoints(engine: Engine) -> Vec<String> {
    match engine {
        Engine::Podman => vec![MACHINE.into()],
        // The generic pipe can belong to another Docker-compatible engine.
        Engine::Docker => vec![
            "npipe:////./pipe/dockerDesktopLinuxEngine".into(),
            "npipe:////./pipe/docker_engine".into(),
        ],
    }
}

#[cfg(windows)]
use windows_endpoints as endpoints;

// Only use a Podman-managed loopback connection to a non-root user socket.
// Never accept the CLI's arbitrary default connection or a remote SSH host.
fn local_machine_user(bytes: &[u8]) -> Option<String> {
    let entries = serde_json::from_slice::<Vec<serde_json::Value>>(bytes).ok()?;
    let mut named = entries.iter().filter(|entry| entry["Name"] == MACHINE);
    let entry = named.next()?;
    if named.next().is_some() || entry["IsMachine"] != true {
        return None;
    }
    let (user, rest) = entry["URI"]
        .as_str()?
        .strip_prefix("ssh://")?
        .split_once("@127.0.0.1:")?;
    let (port, uid) = rest
        .strip_suffix("/podman/podman.sock")?
        .split_once("/run/user/")?;
    (!user.is_empty()
        && !user.starts_with('-')
        && !user.eq_ignore_ascii_case("root")
        && user != "0"
        && user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && matches!(port.parse::<u16>(), Ok(1..))
        && matches!(uid.parse::<u32>(), Ok(1..)))
    .then(|| user.to_owned())
}

pub(super) fn machine_user(
    runtime: &Runtime,
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
) -> Option<String> {
    exchange(
        runtime
            .base_command()
            .args(["system", "connection", "list", "--format", "json"]),
        Vec::new(),
        65536,
        8,
        cancel,
        log,
    )
    .and_then(|data| local_machine_user(&data))
}

#[cfg(not(windows))]
fn endpoints(engine: Engine) -> Vec<String> {
    if engine == Engine::Podman {
        #[cfg(target_os = "macos")]
        return vec![format!(
            "unix://{}",
            std::env::temp_dir()
                .join("podman/podman-machine-default-api.sock")
                .display()
        )];
        #[cfg(not(target_os = "macos"))]
        return vec![String::new()];
    }
    let mut paths = Vec::new();
    if let Some(base) = directories::BaseDirs::new() {
        if let Some(dir) = base.runtime_dir() {
            paths.push(dir.join("docker.sock"));
        }
        paths.push(base.home_dir().join(".docker/run/docker.sock"));
        paths.push(base.home_dir().join(".docker/desktop/docker.sock"));
    }
    paths.push(PathBuf::from("/var/run/docker.sock"));
    paths
        .into_iter()
        .filter(|p| p.is_absolute() && p.exists())
        .map(|p| format!("unix://{}", p.display()))
        .collect()
}

const INSTALL: &str = "Install Podman or Docker Desktop to enable container analysis.";

// Only check for installed files until the user authorizes analysis.
pub(crate) fn installation_hint() -> Option<&'static str> {
    (!PODMAN
        .iter()
        .chain(DOCKER)
        .any(|p| std::path::Path::new(p).is_file()))
    .then_some(INSTALL)
}

const SERVER_FORMAT: &str = "{{.Server.Os}}|{{range .Server.Components}}{{.Name}}|{{end}}";

fn docker_server(data: &[u8], log: &dyn Fn(&str)) -> bool {
    let reply = String::from_utf8_lossy(data);
    let mut fields = reply.trim().split('|');
    if fields.next() != Some("linux") {
        log("Docker must be running Linux containers.");
        return false;
    }
    if fields.clone().any(|name| name == "Podman Engine") {
        log(
            "This Docker endpoint is served by Podman. Use the native rootless Podman connection or start Docker Desktop's Linux engine.",
        );
        return false;
    }
    if !fields.any(|name| name == "Engine") {
        log("Cannot confirm a Docker Engine behind this endpoint. Skipping it.");
        return false;
    }
    true
}

fn ready(runtime: &Runtime, cancel: &AtomicBool, log: &dyn Fn(&str)) -> bool {
    let args = match runtime.engine {
        Engine::Podman => ["info", "--format", "{{.Host.Security.Rootless}}"],
        Engine::Docker => ["version", "--format", SERVER_FORMAT],
    };
    exchange(runtime.command().args(args), vec![], 4096, 8, cancel, log).is_some_and(|reply| {
        match runtime.engine {
            Engine::Podman => String::from_utf8_lossy(&reply).trim() == "true",
            Engine::Docker => docker_server(&reply, log),
        }
    })
}

pub(super) fn discover(
    first: Engine,
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
) -> Result<Runtime, &'static str> {
    let mut installed = false;
    for (engine, paths) in [(Engine::Podman, PODMAN), (Engine::Docker, DOCKER)] {
        if first == Engine::Docker && engine == Engine::Podman {
            continue;
        }
        for binary in paths.iter().map(PathBuf::from).filter(|p| p.is_file()) {
            installed = true;
            for endpoint in endpoints(engine) {
                let mut runtime = Runtime {
                    machine_user: None,
                    binary: binary.clone(),
                    endpoint,
                    engine,
                };
                if runtime.endpoint == MACHINE {
                    let Some(user) = machine_user(&runtime, cancel, log) else {
                        log(
                            "No verified local rootless Podman machine connection. Check podman machine list.",
                        );
                        continue;
                    };
                    runtime.machine_user = Some(user);
                }
                if runtime.endpoint.starts_with("npipe:") {
                    log(&format!("Checking Docker endpoint {}", runtime.endpoint));
                }
                let name = match engine {
                    Engine::Podman => "rootless Podman",
                    Engine::Docker => "Docker (Linux containers)",
                };
                if ready(&runtime, cancel, log) {
                    log(&format!("Selected {name} at {}", binary.display()));
                    return Ok(runtime);
                }
                log(&format!(
                    "{} did not report a ready {name} runtime.",
                    binary.display()
                ));
            }
        }
    }
    Err(if installed {
        "Start rootless Podman or Docker with Linux containers."
    } else {
        INSTALL
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_pipe_requires_linux_docker_and_rejects_podman_compatibility_api() {
        assert!(docker_server(b"linux|Engine|containerd|runc|\r\n", &|_| {}));
        for response in [
            "linux|Podman Engine|Conmon|",
            "linux|Podman Engine|Engine|",
            "linux",
            "windows|Engine|",
        ] {
            assert!(!docker_server(response.as_bytes(), &|_| {}));
        }
    }

    #[test]
    fn windows_prefers_dedicated_linux_engine_and_local_podman_machine() {
        assert_eq!(windows_endpoints(Engine::Podman), [MACHINE]);
        assert_eq!(
            windows_endpoints(Engine::Docker)[0],
            "npipe:////./pipe/dockerDesktopLinuxEngine"
        );
        let entries = r#"[{"Name":"podman-machine-default","IsMachine":true,"URI":"ssh://user@127.0.0.1:53298/run/user/1000/podman/podman.sock"}]"#;
        assert_eq!(
            local_machine_user(entries.as_bytes()).as_deref(),
            Some("user")
        );
        let duplicate = format!("[{0},{0}]", &entries[1..entries.len() - 1]);
        assert!(local_machine_user(duplicate.as_bytes()).is_none());
        for (from, to) in [
            ("127.0.0.1", "example.com"),
            ("user@", "root@"),
            ("user@", "0@"),
            ("user@", "--help@"),
            ("user@", "user name@"),
            ("user@", "@"),
            ("/1000/", "/0/"),
            ("true", "false"),
            ("53298", "53298@other:22"),
        ] {
            assert!(local_machine_user(entries.replace(from, to).as_bytes()).is_none());
        }
    }

    #[test]
    fn only_fixed_install_locations() {
        assert!(
            PODMAN
                .iter()
                .chain(DOCKER)
                .all(|p| std::path::Path::new(p).is_absolute())
        );
        let cmd = Runtime {
            binary: PODMAN[0].into(),
            machine_user: None,
            endpoint: String::new(),
            engine: Engine::Podman,
        }
        .command();
        assert!(cmd.get_args().any(|s| s == "--remote=false"));
    }
}
