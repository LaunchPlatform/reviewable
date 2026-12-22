//! Transfer indexed text over stdin. Neither Docker nor the worker gets a
//! checkout path. Only the trusted launcher has access to the Docker socket.

use std::collections::HashMap;
use std::collections::HashSet;
use std::io::Read;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use super::AnalysisOutcome;
use super::AnalysisQuery;
use super::SemanticLink;

mod image;
mod machine;
mod profile;
mod registry;
mod runtime;
mod session;
pub(super) use session::{Container, rust_session};
pub(super) const ROOT: &str = "/tmp/reviewable-source";
pub(crate) use image::edit;
pub(crate) use runtime::installation_hint;

include!("../../packaging/analysis/src/snapshot.rs");
const MAX_OUTPUT: u64 = 4 * 1024 * 1024;

// A compromised analyzer may lie about a definition. It must never be able
// to name a file outside this snapshot or introduce an unsolicited query.
fn validated(
    bytes: &[u8],
    files: &[(String, String)],
    queries: &[AnalysisQuery],
) -> Option<Vec<SemanticLink>> {
    if bytes.len() > usize::try_from(MAX_OUTPUT).ok()? {
        return None;
    }
    let links: Vec<SemanticLink> = serde_json::from_slice(bytes).ok()?;
    checked_links(links, files, queries)
}

fn checked_links(
    links: Vec<SemanticLink>,
    files: &TextFiles,
    queries: &[AnalysisQuery],
) -> Option<Vec<SemanticLink>> {
    if links.len() > queries.len() {
        return None;
    }
    let mut requested: HashSet<_> = queries
        .iter()
        .map(|q| (q.file.as_str(), q.start, q.end, q.name.as_str()))
        .collect();
    let line_counts: HashMap<_, _> = files
        .iter()
        .map(|(p, t)| (p.as_str(), t.lines().count()))
        .collect();
    for link in &links {
        if !requested.remove(&(
            link.file.as_str(),
            link.start,
            link.end,
            link.target_name.as_str(),
        )) || link.target_line == 0
            || crate::idx(link.target_line) > *line_counts.get(link.target_file.as_str())?
        {
            return None;
        }
    }
    Some(links)
}

fn digest(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Engine {
    Podman,
    Docker,
}

#[derive(Clone)]
struct Runtime {
    engine: Engine,
    binary: PathBuf,
    endpoint: String,
    // Machine SSH can default to root even when the selected socket is rootless.
    machine: Option<machine::Machine>,
    #[cfg(windows)]
    _executable: Option<std::sync::Arc<std::fs::File>>,
}

impl Runtime {
    fn base_command(&self) -> Command {
        let mut cmd = Command::new(&self.binary);
        cmd.env_clear()
            .current_dir(self.binary.parent().expect("absolute executable"));
        #[cfg(unix)]
        cmd.env(
            "PATH",
            "/usr/bin:/bin:/usr/sbin:/sbin:/usr/local/bin:/opt/homebrew/bin",
        );
        #[cfg(windows)]
        cmd.env(
            "PATH",
            r"C:\Windows\System32;C:\Windows;C:\Windows\System32\OpenSSH",
        );
        for key in [
            "HOME",
            "USER",
            "XDG_RUNTIME_DIR",
            "SystemRoot",
            #[cfg(windows)]
            "ProgramData",
            "USERPROFILE",
            "TEMP",
            "TMP",
            "LOCALAPPDATA",
            "APPDATA",
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd
    }

    fn command(&self) -> Command {
        let mut cmd = self.base_command();
        if self.engine == Engine::Podman {
            if let Some(machine) = &self.machine {
                // Never resolve a mutable connection name again after validation.
                cmd.args(["--url", &machine.uri, "--identity", &machine.identity]);
            } else if self.endpoint.is_empty() {
                cmd.arg("--remote=false");
            } else {
                cmd.args(["--url", &self.endpoint]);
            }
        } else {
            cmd.args(["--host", &self.endpoint]);
        }
        cmd
    }

    fn create(&self, image: &str, profile: &std::path::Path) -> Command {
        self.create_for(image, profile, "120")
    }

    fn create_for(&self, image: &str, profile: &std::path::Path, timeout: &str) -> Command {
        let mut cmd = self.command();
        cmd.arg("create");
        if self.engine == Engine::Podman {
            cmd.arg("--read-only-tmpfs=false");
        }
        let mut seccomp = std::ffi::OsString::from("--security-opt=seccomp=");
        seccomp.push(profile);
        cmd.arg(seccomp).args([
            "--interactive",
            "--pull=never",
            "--network=none",
            "--no-healthcheck",
            "--read-only",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--user=65534:65534",
            "--pids-limit=128",
            "--memory=2g",
            "--memory-swap=2g",
            "--cpus=2",
            "--log-driver=none",
            "--ipc=none",
            "--ulimit=nofile=1024:1024",
            "--ulimit=core=0:0",
            "--tmpfs=/tmp:rw,nosuid,nodev,noexec,size=256m,mode=1777",
            "--entrypoint=/usr/bin/timeout",
            image,
            "-k",
            "5",
            timeout,
            "/usr/local/bin/analysis-worker",
        ]);
        cmd
    }
}

// Map known engine errors to actionable messages. Raw stderr can contain
// source snippets, registry credentials or attacker-controlled control codes.
fn diagnostic(bytes: &[u8]) -> Option<&'static str> {
    let text = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    let text = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("warning:"))
        .collect::<Vec<_>>()
        .join("\n");
    if text.contains("offline cargo metadata failed") {
        return Some(
            "Offline Cargo metadata failed. Check the root lockfile, path dependencies and matching workspace members.",
        );
    }
    if text.contains("opening seccomp profile") {
        return Some(
            if text.contains("defaultaction") || text.contains("file name too long") {
                "The engine treated inline seccomp JSON as a filename. Check which engine serves the Docker endpoint."
            } else if text.contains("error response from daemon") {
                "The container engine could not read the seccomp profile."
            } else if text.contains("access is denied") || text.contains("permission denied") {
                "The Docker CLI was denied read access to the local seccomp profile."
            } else if text.contains("cannot find")
                || text.contains("no such file")
                || text.contains("not found")
            {
                "The Docker CLI could not read the local seccomp profile. File or directory not found."
            } else {
                "The Docker CLI could not read the local seccomp profile."
            },
        );
    }
    [
        (
            "missing process isolation",
            "Worker refused to read sources. Verify cgroup v2 CPU, memory and PID limits, seccomp and no-new-privileges.",
        ),
        ("analysis failed", "The worker started but language-server analysis failed."),
        ("swift compilation database too large", "Swift snapshot exceeds the compilation database limit. Try a smaller project."),
        ("memory.swap.max", "Worker requires an effective zero swap limit. Check cgroup v2 memory.swap.max and swap accounting."),
        ("cpu.max", "The Linux runtime cannot apply the CPU quota. Check cgroup v2 delegation."),
        ("pids.max", "The Linux runtime cannot apply the process limit. Check cgroup v2 delegation."),
        ("memory.max", "The runtime cannot apply memory.max. On Windows try a fresh rootless WSL machine with Podman 6.2.0 or newer."),
        ("setrlimit", "The runtime could not set the worker's file or core limits."),
        ("failed to mount", "The runtime could not mount the required worker filesystems."),
        ("executable file not found", "Worker executable missing. Check your custom Containerfile and image entrypoint."),
        ("compacting json for seccomp", "Docker could not parse the seccomp profile JSON."),
        ("seccomp is not enabled", "The Linux engine needs kernel seccomp support."),
        ("seccomp is not supported", "The selected engine lacks seccomp support."),
        ("file name too long", "The engine rejected an overlong filename. Check the selected container endpoint."),
        ("unsupported scheme", "The CLI does not support this connection type."),
        ("failed to fetch anonymous token", "The build could not reach the registry token service. Check engine DNS and registry access."),
        ("connection refused", "Start the local container engine or Podman machine."),
        ("no space left","Free disk space in the container engine's storage."),
        ("certificate","Check the build environment's TLS certificate authorities."),
        ("unauthorized","Registry authentication failed."),
        (
            "permission denied",
            "Permission denied. Check access to the local engine and build files.",
        ),

        ("cgroup","The engine could not enforce the required resource limits."),
        ("cannot connect","Start the local container engine."),
        ("failed to download","Could not download a build dependency."),
        ("could not resolve","Check DNS access for image builds."),
        ("too many requests","The registry rate limit was reached."),
        ("oci runtime", "The OCI runtime failed to run the worker. Check the engine's runtime logs."),
        ("crun:", "Podman's crun runtime could not run the worker."),
        ("seccomp", "The CLI reported a seccomp error. Verify custom profiles are supported on this Linux engine."),
    ]
    .into_iter()
    .find_map(|(pattern, hint)| text.contains(pattern).then_some(hint))
}

// Never block cancellation on a full stdin pipe. Stop reading oversized
// responses and bound the lifetime of each Docker CLI invocation.
fn exchange(
    cmd: &mut Command,
    input: Vec<u8>,
    limit: u64,
    seconds: u64,
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
) -> Option<Vec<u8>> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    // Never inherit Docker contexts, proxy injection, registry credentials
    // or a user-selected remote Buildx builder.
    let config = tempfile::tempdir()
        .map_err(|_| log("Cannot create private CLI configuration."))
        .ok()?;
    cmd.env("DOCKER_CONFIG", config.path());
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| log(&format!("Cannot start container CLI. {e}")))
        .ok()?;
    let mut stderr = child.stderr.take()?;
    let (send, errors) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut tail = Vec::new();
        let mut chunk = [0; 4096];
        while let Ok(n) = stderr.read(&mut chunk) {
            if n == 0 {
                break;
            }
            if tail.len() > 16384 {
                tail.drain(..8192);
            }
            tail.extend_from_slice(&chunk[..n]);
        }
        let _ = send.send(diagnostic(&tail));
    });
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.take(limit + 1).read_to_end(&mut bytes).ok()?;
        (u64::try_from(bytes.len()).ok()? <= limit).then_some(bytes)
    });
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(status)) => {
                log(&format!("Container CLI returned {status}."));
                if status.code() == Some(125) {
                    log(
                        "Exit 125 indicates a container engine error. Check the local engine or Podman machine logs.",
                    );
                }
                if let Ok(Some(hint)) = errors.recv_timeout(Duration::from_millis(200)) {
                    log(hint);
                }
                return None;
            }
            Ok(None) if !cancel.load(Ordering::Relaxed) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(30));
            }
            _ => {
                if !cancel.load(Ordering::Relaxed) {
                    log("Container CLI stopped responding.");
                }
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    writer.join().ok()?.ok()?;
    reader.join().ok()?
}

fn failed_before_start(
    runtime: &Runtime,
    id: &str,
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
) -> bool {
    let Some(bytes) = exchange(
        runtime
            .command()
            .args(["container", "inspect", "--format", "{{json .State}}", id]),
        vec![],
        16384,
        5,
        cancel,
        log,
    ) else {
        return false;
    };
    report_state(&bytes, log)
}

fn report_state(bytes: &[u8], log: &dyn Fn(&str)) -> bool {
    let Ok(state) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return false;
    };
    // Never display arbitrary engine output, which can include source text.
    if let Some(hint) = state["Error"]
        .as_str()
        .and_then(|s| diagnostic(s.as_bytes()))
    {
        log(hint);
    }
    if state["OOMKilled"] == true {
        log("Worker exceeded its memory limit.");
    } else {
        match state["Status"].as_str() {
            Some("created" | "configured" | "initialized") => {
                log("The engine created the container but could not start the worker.");
                return state["Running"] == false
                    && state["StartedAt"]
                        .as_str()
                        .is_some_and(|time| time.starts_with("0001-01-01T00:00:00"));
            }
            Some("running") => log("The worker was still running when the CLI stopped."),
            Some("exited" | "stopped") => {
                if let Some(code) = state["ExitCode"].as_i64() {
                    log(&format!("Worker container exited with code {code}."));
                }
            }
            _ => {}
        }
    }
    false
}

fn analyze(
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
) -> Result<Vec<SemanticLink>, &'static str> {
    if !valid_snapshot(files) {
        return Err(
            "Expected Swift sources or a Rust crate with lib.rs or main.rs, at most 4096 files and 32 MiB.",
        );
    }
    let input = serde_json::to_vec(&(files, queries)).map_err(|_| "Cannot encode snapshot.")?;
    if input.len() > MAX_INPUT {
        return Err("Encoded snapshot exceeds 32 MiB.");
    }
    let runtime = runtime::discover(Engine::Podman, cancel, log)?;
    let kind = snapshot_kind(files);
    let bytes = match launch(&runtime, kind, input, cancel, log)? {
        Some(bytes) => bytes,
        None if runtime.engine == Engine::Podman && !cancel.load(Ordering::Relaxed) => {
            log(
                "Podman could not start the worker. Checking local Docker with the same isolation requirements.",
            );
            let docker = runtime::discover(Engine::Docker, cancel, log)?;
            let retry =
                serde_json::to_vec(&(files, queries)).map_err(|_| "Cannot encode snapshot.")?;
            launch(&docker, kind, retry, cancel, log)?
                .ok_or("Docker could not start the worker.")?
        }
        None => return Err("Could not start the worker. See Logs for details."),
    };
    validated(&bytes, files, queries).ok_or("Container engine returned invalid analysis results.")
}

// None permits an alternate engine only before creation or after a confirmed
// pre-start failure and successful removal. Never replay a running or exited worker.
fn launch(
    runtime: &Runtime,
    kind: super::AnalyzerKind,
    input: Vec<u8>,
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
) -> Result<Option<Vec<u8>>, &'static str> {
    let image = image::ensure(runtime, kind, cancel, log)?;
    profile::with_profile(runtime, log, |profile| {
        run_worker(runtime, &image, profile, kind, input, cancel, log)
    })
}

fn run_worker(
    runtime: &Runtime,
    image: &str,
    profile: &std::path::Path,
    kind: super::AnalyzerKind,
    input: Vec<u8>,
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
) -> Result<Option<Vec<u8>>, &'static str> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Analysis cancelled.");
    }
    log("Creating read-only worker with seccomp, resource limits and no network.");
    // Finish creation even on cancellation so we get the ID for cleanup.
    let cleanup = AtomicBool::new(false);
    let id = exchange(
        &mut runtime.create(image, profile),
        Vec::new(),
        128,
        30,
        &cleanup,
        log,
    )
    .and_then(|b| String::from_utf8(b).ok())
    .ok_or("Cannot create the isolated worker. See Logs for details.")?;
    let id = id.trim();
    if !digest(id) {
        return Err("Container engine returned an invalid container ID.");
    }
    log(&format!("Starting the offline {kind:?} worker…"));
    let output = exchange(
        runtime.command().args(["start", "-ai", id]),
        input,
        MAX_OUTPUT,
        150,
        cancel,
        log,
    );
    let never_started = output.is_none()
        && !cancel.load(Ordering::Relaxed)
        && failed_before_start(runtime, id, cancel, log);
    exchange(
        runtime.command().args(["rm", "--force", "--volumes", id]),
        Vec::new(),
        128,
        30,
        &cleanup,
        log,
    )
    .ok_or("Could not confirm container cleanup. Check stopped containers.")?;
    if output.is_none() && !never_started {
        return Err("Worker did not return results. See Logs for engine and worker details.");
    }
    Ok(output)
}

pub(super) fn run(
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
) -> AnalysisOutcome {
    if cancel.load(Ordering::Relaxed) {
        return AnalysisOutcome::Cancelled;
    }
    match analyze(files, queries, cancel, log) {
        _ if cancel.load(Ordering::Relaxed) => AnalysisOutcome::Cancelled,
        Ok(links) => AnalysisOutcome::Ready(links),
        Err(message) => AnalysisOutcome::Failed(format!("{message} Using syntax only.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Vec<(String, String)>, Vec<AnalysisQuery>) {
        (
            vec![
                (
                    "src/lib.rs".into(),
                    "mod item;\nfn f(){ item::ping(); }\n".into(),
                ),
                ("src/item.rs".into(), "pub fn ping() {}\n".into()),
            ],
            vec![AnalysisQuery {
                macro_call: false,
                file: "src/lib.rs".into(),
                start: 24,
                end: 28,
                name: "ping".into(),
            }],
        )
    }

    #[test]
    fn profile_denies_unlisted_calls_and_engine_logs_do_not_echo_arbitrary_input() {
        let profile: serde_json::Value =
            serde_json::from_slice(include_bytes!("../../packaging/analysis/seccomp.json"))
                .unwrap();
        assert_eq!(profile["defaultAction"], "SCMP_ACT_ERRNO");
        for rule in profile["syscalls"].as_array().unwrap() {
            if rule["action"] != "SCMP_ACT_ALLOW" {
                continue;
            }
            for name in rule["names"].as_array().unwrap() {
                assert!(!matches!(
                    name.as_str(),
                    Some("socket" | "mount" | "ptrace" | "unshare" | "bpf" | "setns" | "clone3")
                ));
                if name == "clone" {
                    assert_eq!(rule["args"][0]["op"], "SCMP_CMP_MASKED_EQ");
                }
            }
        }
        assert_eq!(diagnostic(b"secret contents"), None);
        let hint=diagnostic(b"failed to fetch anonymous token: dial tcp: lookup auth.docker.io on private-address:53: connection refused").unwrap();
        assert!(hint.contains("registry") && !hint.contains("private-address"));
        assert!(
            diagnostic(b"missing or ineffective memory.swap.max")
                .unwrap()
                .contains("zero swap")
        );
        assert!(
            diagnostic(b"analysis failed")
                .unwrap()
                .contains("language-server")
        );
        assert!(
            diagnostic(b"secret contents missing process isolation")
                .unwrap()
                .contains("cgroup v2")
        );
    }

    #[test]
    fn snapshot_accepts_only_relative_rust_sources() {
        let (mut files, _) = fixture();
        assert!(valid_snapshot(&files));
        for bad in [
            "../lib.rs",
            "/lib.rs",
            "C:/lib.rs",
            "src\\lib.rs",
            ".git/lib.rs",
            "Cargo.toml",
            "src//lib.rs",
            "src/lib.rs",
        ] {
            files[1].0 = bad.into();
            assert!(!valid_snapshot(&files), "{bad}");
        }
    }

    #[test]
    fn swift_snapshot_rejects_manifests_and_mixed_files() {
        let mut files = vec![("Sources/main.swift".into(), String::new())];
        assert!(valid_snapshot(&files));
        files.push((String::new(), String::new()));
        for name in [
            "Package.swift",
            "sub/Package@swift-6.1.swift",
            "../bad.swift",
            "compile_commands.json",
            "src/lib.rs",
            ".swiftpm/file.swift",
        ] {
            files[1].0 = name.to_owned();
            assert!(!valid_snapshot(&files), "{name}");
        }
    }

    #[cfg(feature = "analysis-worker")]
    #[test]
    fn swift_database_treats_filenames_as_literal_absolute_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let files = vec![
            ("-flag.swift".into(), String::new()),
            ("Source/@a b.swift".into(), String::new()),
        ];
        stage(&root, &files).unwrap();
        let db: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join("compile_commands.json")).unwrap())
                .unwrap();
        assert_eq!(
            db[0]["arguments"][4],
            serde_json::json!(root.join("-flag.swift"))
        );
        assert_eq!(
            db[1]["arguments"][5],
            serde_json::json!(root.join("Source/@a b.swift"))
        );
        assert!(db[0].get("command").is_none());
        assert!(!root.join("Package.swift").exists());
        assert!(!root.join("Cargo.toml").exists());
    }

    #[test]
    fn output_must_match_query_and_snapshot() {
        let (files, queries) = fixture();
        let mut link = SemanticLink {
            file: queries[0].file.clone(),
            start: 24,
            end: 28,
            target_file: files[1].0.clone(),
            target_line: 1,
            target_name: "ping".into(),
        };
        let check = |l: &SemanticLink| {
            validated(&serde_json::to_vec(&[l]).unwrap(), &files, &queries).is_some()
        };
        assert!(check(&link));
        link.target_line = 2;
        assert!(!check(&link));
        link.target_line = 1;
        link.start = 25;
        assert!(!check(&link));
        link.start = 24;
        link.target_file = "../lib.rs".into();
        assert!(!check(&link));
        assert!(validated(b"{}", &files, &queries).is_none());
        assert!(validated(&vec![b' '; 4 * 1024 * 1024 + 1], &files, &queries).is_none());
    }

    #[test]
    fn rejects_ignored_docker_limits() {
        for swap in [
            None,
            Some(""),
            Some("max"),
            Some("1"),
            Some("-1"),
            Some("+0"),
            Some("0 1"),
        ] {
            assert!(!swap_disabled(swap));
        }
        assert!(swap_disabled(Some("0\n")));
        for (memory, pids, cpu) in [
            ("0", "128", "1 1"),
            ("2147483649", "128", "1 1"),
            ("1024", "129", "1 1"),
            ("1024", "0", "1 1"),
            ("1024", "128", "1 0"),
            ("1024", "128", "200001 100000"),
            ("1024", "128", "0 1"),
        ] {
            assert!(!limits_enforced(memory, pids, cpu));
        }
        assert!(limits_enforced("2147483648\n", "128\n", "200000 100000\n"));
        assert!(!limits_enforced("17179869184", "max", "400000 100000"));
        assert!(!limits_enforced("max", "128", "200000 100000"));
        assert!(!limits_enforced("1024", "128", "max 100000"));
    }

    #[test]
    fn docker_profile_survives_a_changed_working_directory() {
        let runtime = Runtime {
            engine: Engine::Docker,
            binary: std::env::current_exe().unwrap(),
            machine: None,
            #[cfg(windows)]
            _executable: None,
            endpoint: "npipe:////./pipe/dockerDesktopLinuxEngine".into(),
        };
        let dir = tempfile::Builder::new()
            .prefix("Reviewable Temp ")
            .tempdir()
            .unwrap();
        let profile = dir.path().join("seccomp.json");
        std::fs::write(&profile, b"trusted profile").unwrap();
        let mut cmd = runtime.create("sha256:fixture", &profile);
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("seccomp.json"), b"wrong profile").unwrap();
        cmd.current_dir(other.path());
        let arg = cmd
            .get_args()
            .filter_map(|arg| arg.to_str())
            .find_map(|arg| arg.strip_prefix("--security-opt=seccomp="))
            .unwrap();
        let opened = cmd.get_current_dir().unwrap().join(arg);
        assert_eq!(std::fs::read(opened).unwrap(), b"trusted profile");
    }

    #[cfg(windows)]
    #[test]
    fn windows_machine_ssh_preserves_program_data_in_the_clean_environment() {
        let runtime = Runtime {
            engine: Engine::Podman,
            binary: std::env::current_exe().unwrap(),
            machine: Some(machine::fixture()),
            _executable: None,
            endpoint: String::new(),
        };
        let expected = std::env::var_os("ProgramData").expect("Windows ProgramData");
        let cmd = profile::ssh_command(&runtime, "id -u").unwrap();
        assert!(
            cmd.get_envs()
                .any(|(key, value)| key.eq_ignore_ascii_case("ProgramData")
                    && value == Some(expected.as_os_str()))
        );
        assert!(
            !cmd.get_envs()
                .any(|(key, _)| key.eq_ignore_ascii_case("DOCKER_HOST"))
        );
    }

    #[test]
    fn windows_podman_uses_a_machine_connection() {
        let runtime = Runtime {
            engine: Engine::Podman,
            binary: std::env::current_exe().unwrap(),
            machine: Some(machine::fixture()),
            #[cfg(windows)]
            _executable: None,
            endpoint: String::new(),
        };
        let cmd = runtime.command();
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            [
                "--url",
                "ssh://user@127.0.0.1:53298/run/user/1000/podman/podman.sock",
                "--identity",
                r"C:\Users\dev\machine"
            ]
        );
    }

    #[test]
    fn alternate_engine_requires_confirmed_pre_start_failure() {
        let mut state = serde_json::json!({"Status":"configured","Running":false,"StartedAt":"0001-01-01T00:00:00Z","Error":"crun: private-path"});
        let check = |s: &serde_json::Value| {
            report_state(&serde_json::to_vec(s).unwrap(), &|msg| {
                assert!(!msg.contains("private-path"));
            })
        };
        assert!(check(&state));
        for status in ["exited", "running", "stopped", "unknown"] {
            state["Status"] = status.into();
            assert!(!check(&state));
        }
        state["Status"] = "created".into();
        state["StartedAt"] = "2026-01-01T00:00:00Z".into();
        assert!(!check(&state));
        assert!(!report_state(b"unrecognized", &|_| {}));
    }

    #[cfg(unix)]
    #[test]
    fn engine_exit_125_explains_start_failure_without_leaking_stderr() {
        let lines = std::cell::RefCell::new(Vec::new());
        let mut cmd = Command::new("/bin/sh");
        cmd.args([
            "-c",
            "echo 'Error: crun: private-path: OCI runtime error' >&2; exit 125",
        ]);
        assert!(
            exchange(&mut cmd, vec![], 128, 5, &AtomicBool::new(false), &|msg| {
                lines.borrow_mut().push(msg.to_owned());
            })
            .is_none()
        );
        let log = lines.into_inner().join(" ");
        assert!(
            log.contains("125") && log.contains("OCI runtime") && !log.contains("private-path"),
            "{log}"
        );
    }

    #[test]
    fn docker_profile_error_distinguishes_local_read_from_server_reinterpretation() {
        let local = diagnostic(br"opening seccomp profile (C:\private\seccomp.json) failed: The system cannot find the file specified.").unwrap();
        assert!(
            local.contains("Docker CLI") && !local.contains("private"),
            "{local}"
        );
        let server = diagnostic(br#"Error response from daemon: opening seccomp profile ({"defaultAction":"SCMP_ACT_ERRNO"}): file name too long"#).unwrap();
        assert!(
            server.contains("inline") && !server.contains("defaultAction"),
            "{server}"
        );
    }

    #[test]
    fn seccomp_errors_identify_the_failing_stage() {
        let open =
            diagnostic(b"opening seccomp profile (private-path) failed: file not found").unwrap();
        assert!(open.contains("read") && !open.contains("private-path"));
        assert_ne!(
            Some(open),
            diagnostic(b"compacting json for seccomp profile failed")
        );
        assert_eq!(
            diagnostic(b"WARNING: daemon is not using the default seccomp profile"),
            None
        );
    }

    #[test]
    fn local_only_no_host_mount_or_automatic_pull() {
        let docker = Runtime {
            engine: Engine::Docker,
            binary: std::env::current_exe().unwrap(),
            machine: None,
            #[cfg(windows)]
            _executable: None,
            endpoint: "unix:///var/run/docker.sock".into(),
        };
        let id = "a".repeat(64);
        assert!(digest(&id));
        assert!(!digest("latest"));
        let cmd = docker.create(
            &format!("sha256:{id}"),
            std::path::Path::new("profile.json"),
        );
        let args: Vec<_> = cmd.get_args().map(|v| v.to_str().unwrap()).collect();
        for arg in [
            "--security-opt=seccomp=profile.json",
            "--ipc=none",
            "--read-only",
            "--network=none",
            "--pull=never",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--user=65534:65534",
            "--pids-limit=128",
            "--memory=2g",
            "--memory-swap=2g",
            "--cpus=2",
        ] {
            assert!(args.contains(&arg), "{arg}");
        }
        assert!(
            !args.iter().any(|s| s.starts_with("--volume")
                || s.starts_with("--mount")
                || s.starts_with("-v"))
        );
        let (files, queries) = fixture();
        assert!(matches!(
            run(&files, &queries, &AtomicBool::new(true), &|_| {}),
            AnalysisOutcome::Cancelled
        ));
    }

    #[cfg(feature = "analysis-worker")]
    #[test]
    #[ignore = "requires installed rust-analyzer, only runs a fixed test fixture"]
    fn synthetic_crate_resolves_cross_file_reference() {
        let dir = crate::test_support::TempDir::new("worker-test");
        let root = dir.join("source");
        let (files, queries) = fixture();
        stage(&root, &files).unwrap();
        let cancel = AtomicBool::new(false);
        let analyzer = super::super::resolve_rust_analyzer(&root).unwrap();
        let result = super::super::drive(&analyzer, &root, &files, &queries, &cancel, &mut |_| {})
            .ok()
            .expect("analyze fixture");
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].target_file, "src/item.rs");
        assert_eq!(result[0].target_line, 1);
    }

    #[test]
    #[ignore = "requires a provisioned local worker with cgroup v2 limits"]
    fn resolves_cross_file_reference_in_docker() {
        let (files, queries) = fixture();
        let result = analyze(&files, &queries, &AtomicBool::new(false), &|msg| {
            eprintln!("{msg}");
        })
        .unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].target_file, "src/item.rs");
        assert_eq!(result[0].target_line, 1);
    }

    #[test]
    #[ignore = "requires a capable local Linux engine and Swift worker build"]
    fn resolves_swift_reference_in_container() {
        let files = vec![
            ("Sources/Helper.swift".into(), "func hello() {}\n".into()),
            (
                "Sources/App.swift".into(),
                "func main() { hello() }\n".into(),
            ),
        ];
        let queries = [AnalysisQuery {
            macro_call: false,
            file: "Sources/App.swift".into(),
            start: 14,
            end: 19,
            name: "hello".into(),
        }];
        let links = analyze(&files, &queries, &AtomicBool::new(false), &|msg| {
            eprintln!("{msg}");
        })
        .unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target_file, "Sources/Helper.swift");
        assert_eq!(links[0].target_line, 1);
    }
}
