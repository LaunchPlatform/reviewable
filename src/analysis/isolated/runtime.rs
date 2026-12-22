//! Probe local engines without project data or an inherited remote context.
use super::{Engine, Runtime, exchange, machine};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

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

#[cfg(any(windows, test))]
fn windows_podman(local: Option<&std::path::Path>) -> Vec<PathBuf> {
    let mut paths = vec![PathBuf::from(r"C:\Program Files\RedHat\Podman\podman.exe")];
    if let Some(base) = local.filter(|p| p.is_absolute()) {
        paths.push(base.join("Programs").join("Podman").join("podman.exe"));
    }
    paths
}

// The per-user MSI location is writable. Verify the executable itself with
// Windows trust policy, not just its directory or the original installer.
// Deny writes and replacement while the runtime is in use.
#[cfg(windows)]
fn signed_podman(
    path: &std::path::Path,
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
) -> Option<std::fs::File> {
    use std::fs::{self, File};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::process::Command;
    if !matches!(path.components().next()?,std::path::Component::Prefix(p) if matches!(p.kind(),std::path::Prefix::Disk(_)))
    {
        return None;
    }
    for part in path.ancestors() {
        if fs::symlink_metadata(part).ok()?.file_attributes() & 0x400 != 0 {
            return None;
        }
    }
    let file = File::options().read(true).share_mode(1).open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    // Fixed script, no interpolation, profiles or user module search paths.
    let script = r#"
$ErrorActionPreference = 'Stop'
$s = Microsoft.PowerShell.Security\Get-AuthenticodeSignature -LiteralPath $env:REVIEWABLE_CANDIDATE
if ($s.Status -ne 'Valid') { exit 1 }
$c = $s.SignerCertificate
if ($c.GetNameInfo('SimpleName', $false) -notin @('Red Hat, LLC', 'Red Hat, Inc.')) { exit 1 }
if ($c.Subject -notmatch '(^|,\s*)OU=Podman(,|$)') { exit 1 }
[Console]::Write('verified')
"#;
    let mut verify = Command::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");
    verify
        .env_clear()
        .current_dir(r"C:\Windows\System32")
        .env("SystemRoot", r"C:\Windows")
        .env("windir", r"C:\Windows")
        .env(
            "PSModulePath",
            r"C:\Windows\System32\WindowsPowerShell\v1.0\Modules",
        )
        .env("REVIEWABLE_CANDIDATE", path)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            script,
        ]);
    (exchange(&mut verify, vec![], 32, 20, cancel, log)? == b"verified").then_some(file)
}

fn podman_paths() -> Vec<PathBuf> {
    #[cfg(windows)]
    return windows_podman(
        directories::BaseDirs::new()
            .as_ref()
            .map(directories::BaseDirs::data_local_dir),
    );
    #[cfg(not(windows))]
    PODMAN.iter().map(PathBuf::from).collect()
}

#[cfg(any(windows, test))]
fn windows_endpoints(engine: Engine) -> Vec<String> {
    match engine {
        Engine::Podman => vec![],
        Engine::Docker => vec![
            "npipe:////./pipe/dockerDesktopLinuxEngine".into(),
            "npipe:////./pipe/docker_engine".into(),
        ],
    }
}
#[cfg(windows)]
use windows_endpoints as endpoints;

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
    (!podman_paths()
        .into_iter()
        .chain(DOCKER.iter().map(PathBuf::from))
        .any(|p| p.is_file()))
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

// Use the engine's view. A machine SSH session can be in another cgroup.
const PODMAN_FORMAT: &str = "{{.Host.Security.Rootless}}|{{.Host.CgroupsVersion}}|{{range .Host.CgroupControllers}}{{.}} {{end}}";
const DELEGATION: &str = "Rootless Podman needs cgroup v2 delegation for memory, cpu and pids. Check the Podman service hierarchy or start Docker Desktop's Linux engine.";

fn podman_ready(data: &[u8], log: &dyn Fn(&str)) -> Result<bool, &'static str> {
    let reply = String::from_utf8_lossy(data);
    let mut fields = reply.trim().split('|');
    if fields.next() != Some("true") {
        log("Podman did not confirm a rootless engine.");
        return Ok(false);
    }
    if fields.next() != Some("v2") {
        log("Podman did not report cgroup v2.");
        return Err(DELEGATION);
    }
    let controllers = fields.next().unwrap_or_default();
    let missing: Vec<_> = ["memory", "cpu", "pids"]
        .into_iter()
        .filter(|required| {
            !controllers
                .split_ascii_whitespace()
                .any(|name| name == *required)
        })
        .collect();
    if !missing.is_empty() {
        log(&format!(
            "Podman is missing cgroup v2 controllers ({}). Check cgroup.subtree_control on the ancestors of podman.service inside the Linux host or VM.",
            missing.join(", ")
        ));
        return Err(DELEGATION);
    }
    Ok(fields.next().is_none())
}

fn ready(runtime: &Runtime, cancel: &AtomicBool, log: &dyn Fn(&str)) -> Result<bool, &'static str> {
    let args = match runtime.engine {
        Engine::Podman => ["info", "--format", PODMAN_FORMAT],
        Engine::Docker => ["version", "--format", SERVER_FORMAT],
    };
    let Some(reply) = exchange(runtime.command().args(args), vec![], 4096, 8, cancel, log) else {
        return Ok(false);
    };
    match runtime.engine {
        Engine::Podman => podman_ready(&reply, log),
        Engine::Docker => Ok(docker_server(&reply, log)),
    }
}

pub(super) fn discover(
    first: Engine,
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
) -> Result<Runtime, &'static str> {
    discover_with(
        first,
        cancel,
        log,
        &podman_paths(),
        &DOCKER.iter().map(PathBuf::from).collect::<Vec<_>>(),
        if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Unix
        },
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Platform {
    Windows,
    Unix,
}

fn discover_with(
    first: Engine,
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
    podman: &[PathBuf],
    docker: &[PathBuf],
    platform: Platform,
) -> Result<Runtime, &'static str> {
    let mut failure = None;
    if first == Engine::Podman && !podman.iter().any(|p| p.is_file()) {
        log("Podman executable missing from supported installation locations.");
    }
    for (engine, paths) in [(Engine::Podman, podman), (Engine::Docker, docker)] {
        if first == Engine::Docker && engine == Engine::Podman {
            continue;
        }
        for binary in paths.iter().filter(|p| p.is_file()) {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("Analysis cancelled.");
            }
            #[cfg(windows)]
            let guard = if engine == Engine::Podman {
                let Some(file) = signed_podman(binary, cancel, log) else {
                    let reason = "Cannot verify Windows Podman. Install the official signed CLI (recommend 6.2.0 or newer).";
                    log(reason);
                    failure = Some(reason);
                    continue;
                };
                Some(std::sync::Arc::new(file))
            } else {
                None
            };
            let make = |endpoint, machine| Runtime {
                engine,
                binary: binary.clone(),
                endpoint,
                machine,
                #[cfg(windows)]
                _executable: guard.clone(),
            };
            failure.get_or_insert("Start rootless Podman or Docker with Linux containers.");
            let candidates: Vec<_> = if platform == Platform::Windows && engine == Engine::Podman {
                match machine::list(&make(String::new(), None), cancel, log) {
                    Ok(list) => list
                        .into_iter()
                        .map(|m| make(String::new(), Some(m)))
                        .collect(),
                    Err(reason) => {
                        failure = Some(reason);
                        log(reason);
                        continue;
                    }
                }
            } else {
                endpoints(engine)
                    .into_iter()
                    .map(|e| make(e, None))
                    .collect()
            };
            for runtime in candidates {
                if let Some(m) = &runtime.machine {
                    log(&format!("Checking local Podman machine {}.", m.name));
                } else if runtime.endpoint.starts_with("npipe:") {
                    log(&format!("Checking Docker endpoint {}", runtime.endpoint));
                }
                match ready(&runtime, cancel, log) {
                    Ok(true) => {
                        if let Some(m) = &runtime.machine {
                            log(&format!(
                                "Selected compatible rootless Podman machine {}.",
                                m.name
                            ));
                        } else {
                            log(&format!("Selected Linux engine at {}", binary.display()));
                        }
                        return Ok(runtime);
                    }
                    Ok(false) => log("The local engine did not report a ready runtime."),
                    Err(reason) => {
                        failure = Some(reason);
                        log(reason);
                        if platform == Platform::Windows {
                            log(
                                "Legacy WSL machines may lack delegation after a CLI upgrade. Start a separate rootless machine created with Podman 6.2.0 or newer.",
                            );
                        }
                    }
                }
            }
        }
    }
    Err(failure.unwrap_or(INSTALL))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn podman_requires_rootless_v2_and_each_controller() {
        let log = |_: &str| {};
        assert_eq!(
            podman_ready(b"true|v2|io pids cpu memory cpuset \r\n", &log),
            Ok(true)
        );
        assert_eq!(podman_ready(b"false|v2|memory cpu pids", &log), Ok(false));
        for reply in [
            "true|v1|memory cpu pids",
            "true|v2|",
            "true|v2|cpuset memory pids",
            "true|v2|cpu pids",
            "true|v2|memory cpu",
        ] {
            assert_eq!(podman_ready(reply.as_bytes(), &log), Err(DELEGATION));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn missing_controllers_survive_failed_docker_fallback() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("podman");
        std::fs::write(
            &binary,
            r#"#!/bin/sh
case "$*" in
    *CgroupControllers*) echo 'true|v2|' ;;
    *Rootless*) echo true ;;
    *) exit 1 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
        let result = discover_with(
            Engine::Podman,
            &AtomicBool::new(false),
            &|_| {},
            &[binary],
            &[],
            Platform::Unix,
        );
        assert_eq!(
            result.err(),
            Some(
                "Rootless Podman needs cgroup v2 delegation for memory, cpu and pids. Check the Podman service hierarchy or start Docker Desktop's Linux engine."
            )
        );
    }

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
        assert_eq!(windows_endpoints(Engine::Podman), Vec::<String>::new());
        assert_eq!(
            windows_endpoints(Engine::Docker)[0],
            "npipe:////./pipe/dockerDesktopLinuxEngine"
        );
        let dir = tempfile::tempdir().unwrap();
        let paths = windows_podman(Some(dir.path()));
        assert_eq!(
            paths[0],
            std::path::Path::new(r"C:\Program Files\RedHat\Podman\podman.exe")
        );
        assert_eq!(paths[1], dir.path().join("Programs/Podman/podman.exe"));
        assert_eq!(windows_podman(Some(std::path::Path::new("repo"))).len(), 1);
    }
    #[test]
    fn absent_or_invalid_installation_cannot_start_analysis() {
        let dir = tempfile::tempdir().unwrap();
        let invalid = dir.path().join("podman.exe");
        let probe = || {
            discover_with(
                Engine::Podman,
                &AtomicBool::new(false),
                &|_| {},
                std::slice::from_ref(&invalid),
                &[],
                Platform::Windows,
            )
        };
        assert_eq!(probe().err(), Some(INSTALL));
        std::fs::write(&invalid, b"not an executable").unwrap();
        assert!(probe().is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn legacy_machine_is_skipped_and_every_operation_uses_the_verified_alternative() {
        use super::super::{image, profile, run_worker};
        use crate::analysis::AnalyzerKind;
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("podman");
        fs::write(&binary,r#"#!/bin/sh
set -eu
case "$*" in
'machine list --format json')
 printf '%s\n' '[{"Name":"reviewable-test","Running":true,"RemoteUsername":"user","Port":53298,"IdentityPath":"C:\\Users\\dev\\machine"},{"Name":"podman-machine-default","Running":true,"RemoteUsername":"user","Port":50001,"IdentityPath":"C:\\Users\\dev\\machine"}]'; exit ;;
'system connection list --format json')
 printf '%s\n' '[{"Name":"podman-machine-default-root","Default":true,"URI":"ssh://root@127.0.0.1:50001/run/podman/podman.sock"},{"Name":"podman-machine-default","IsMachine":true,"Identity":"C:\\Users\\dev\\machine","URI":"ssh://user@127.0.0.1:50001/run/user/1000/podman/podman.sock"},{"Name":"reviewable-test","IsMachine":true,"Identity":"C:\\Users\\dev\\machine","URI":"ssh://user@127.0.0.1:53298/run/user/1000/podman/podman.sock"}]'; exit ;;
'machine ssh --username user reviewable-test '*)
 echo ssh >>trace
 exec /bin/sh -c 'id() { echo 1000; }
'"$6" ;;
'--url ssh://user@127.0.0.1:50001/run/user/1000/podman/podman.sock --identity C:\Users\dev\machine info '*)
 echo legacy >>trace; echo 'true|v2|'; exit ;;
'--url ssh://user@127.0.0.1:53298/run/user/1000/podman/podman.sock --identity C:\Users\dev\machine '*)
 shift 4 ;;
*) echo unexpected >>trace; exit 1 ;;
esac
echo "$1" >>trace
case "$1" in
info) echo 'true|v2|cpu io pids memory' ;;
build) test "$2" = --iidfile; printf '%064d\n' 1 >"$3" ;;
image) test "$2" = inspect; printf '%064d\n' 1 ;;
create) test -f "${3#--security-opt=seccomp=}"; printf '%064d\n' 2 ;;
start) cat >/dev/null; exit 125 ;;
container) test "$2" = inspect; echo '{"Status":"configured","Running":false,"StartedAt":"0001-01-01T00:00:00Z"}' ;;
rm) exit 0 ;;
*) exit 1 ;;
esac
"#).unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        let cancel = AtomicBool::new(false);
        let log = |_: &str| {};
        let runtime = discover_with(
            Engine::Podman,
            &cancel,
            &log,
            &[binary],
            &[],
            Platform::Windows,
        )
        .unwrap();
        let kind = AnalyzerKind::Rust;
        let ensure = || image::ensure_in(&runtime, kind, &cancel, &log, dir.path(), "").unwrap();
        let id = ensure();
        assert_eq!(ensure(), id);
        let result = profile::with_profile(&runtime, &log, |path| {
            run_worker(&runtime, &id, path, kind, vec![], &cancel, &log)
        });
        assert_eq!(result, Ok(None));
        assert_eq!(
            fs::read_to_string(dir.path().join("trace"))
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            [
                "legacy",
                "info",
                "build",
                "image",
                "ssh",
                "create",
                "start",
                "container",
                "rm",
                "ssh"
            ]
        );
    }

    #[test]
    fn only_fixed_install_locations() {
        assert!(
            podman_paths()
                .into_iter()
                .chain(DOCKER.iter().map(PathBuf::from))
                .all(|p| p.is_absolute())
        );
        let cmd = Runtime {
            binary: podman_paths()[0].clone(),
            machine: None,
            #[cfg(windows)]
            _executable: None,
            endpoint: String::new(),
            engine: Engine::Podman,
        }
        .command();
        assert!(cmd.get_args().any(|s| s == "--remote=false"));
    }
}
