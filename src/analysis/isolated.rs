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

const MAX_INPUT: usize = 32 * 1024 * 1024;
const MAX_OUTPUT: u64 = 4 * 1024 * 1024;
const ROOTS: [&str; 4] = ["src/lib.rs", "src/main.rs", "lib.rs", "main.rs"];

fn valid_path(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|ext| ext == "rs")
        && path.len() <= 1024
        && !path.contains(['\\', ':', '\0'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && part.len() <= 255)
}

fn valid_snapshot(files: &[(String, String)]) -> bool {
    let mut seen = HashSet::new();
    let mut remaining = MAX_INPUT;
    files.len() <= 4096
        && files.iter().all(|(path, text)| {
            let Some(left) = remaining.checked_sub(path.len() + text.len()) else {
                return false;
            };
            remaining = left;
            valid_path(path) && seen.insert(path.as_str())
        })
        && ROOTS.iter().any(|root| seen.contains(root))
}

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

struct Docker {
    binary: PathBuf,
    endpoint: String,
}

impl Docker {
    fn local() -> Option<Self> {
        let binary = PathBuf::from(std::env::var_os("REVIEWABLE_DOCKER")?);
        if !binary.is_absolute() || !binary.is_file() {
            return None;
        }
        #[cfg(windows)]
        let endpoint = "npipe:////./pipe/docker_engine".to_owned();
        #[cfg(not(windows))]
        let endpoint = {
            let socket = std::env::var("REVIEWABLE_DOCKER_SOCKET")
                .unwrap_or_else(|_| "/var/run/docker.sock".to_owned());
            if !socket.starts_with('/') {
                return None;
            }
            format!("unix://{socket}")
        };
        Some(Self { binary, endpoint })
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.binary);
        cmd.env_clear()
            .current_dir(self.binary.parent().expect("absolute executable"))
            .arg("--host")
            .arg(&self.endpoint);
        #[cfg(windows)]
        if let Some(root) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", root);
        }
        cmd
    }

    fn create(&self, image: &str) -> Command {
        let mut cmd = self.command();
        cmd.args([
            "create",
            "--interactive",
            "--pull=never",
            "--network=none",
            "--read-only",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--user=65534:65534",
            "--pids-limit=128",
            "--memory=2g",
            "--memory-swap=2g",
            "--cpus=2",
            "--log-driver=none",
            "--ipc=private",
            "--tmpfs=/tmp:rw,nosuid,nodev,noexec,size=256m,mode=1777",
            "--entrypoint=/usr/bin/timeout",
            image,
            "-k",
            "5",
            "120",
            "/usr/local/bin/analysis-worker",
        ]);
        cmd
    }
}

// Never block cancellation on a full stdin pipe. Stop reading oversized
// responses and bound the lifetime of each Docker CLI invocation.
fn exchange(
    cmd: &mut Command,
    input: Vec<u8>,
    limit: u64,
    seconds: u64,
    cancel: &AtomicBool,
) -> Option<Vec<u8>> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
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
            Ok(Some(_)) => return None,
            Ok(None) if !cancel.load(Ordering::Relaxed) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(30));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    writer.join().ok()?.ok()?;
    reader.join().ok()?
}

fn analyze(
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
) -> Result<Vec<SemanticLink>, &'static str> {
    if !valid_snapshot(files) {
        return Err(
            "Expected a single Rust crate with lib.rs or main.rs and at most 32 MiB of source.",
        );
    }
    let docker = Docker::local().ok_or("Set REVIEWABLE_DOCKER to an absolute Docker CLI path.")?;
    let image = std::env::var("REVIEWABLE_RUST_IMAGE")
        .ok()
        .filter(|s| s.strip_prefix("sha256:").is_some_and(digest))
        .ok_or("Set REVIEWABLE_RUST_IMAGE to the local worker image ID.")?;
    let input = serde_json::to_vec(&(files, queries)).map_err(|_| "Cannot encode snapshot.")?;
    if input.len() > MAX_INPUT {
        return Err("Encoded snapshot exceeds 32 MiB.");
    }
    // Finish creation even on cancellation so we get the ID for cleanup.
    let cleanup = AtomicBool::new(false);
    let id = exchange(&mut docker.create(&image), Vec::new(), 128, 30, &cleanup)
        .and_then(|b| String::from_utf8(b).ok())
        .ok_or("Docker could not create the isolated worker.")?;
    let id = id.trim();
    if !digest(id) {
        return Err("Docker returned an invalid container ID.");
    }
    let output = exchange(
        docker.command().args(["start", "-ai", id]),
        input,
        MAX_OUTPUT,
        150,
        cancel,
    );
    exchange(
        docker.command().args(["rm", "--force", "--volumes", id]),
        Vec::new(),
        128,
        30,
        &cleanup,
    )
    .ok_or("Could not confirm Docker cleanup. Check stopped containers.")?;
    let bytes = output
        .ok_or("Docker analysis failed or timed out. Check the worker and resource limits.")?;
    validated(&bytes, files, queries).ok_or("Docker returned invalid analysis results.")
}

pub(super) fn run(
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
) -> AnalysisOutcome {
    if cancel.load(Ordering::Relaxed) {
        return AnalysisOutcome::Cancelled;
    }
    match analyze(files, queries, cancel) {
        _ if cancel.load(Ordering::Relaxed) => AnalysisOutcome::Cancelled,
        Ok(links) => AnalysisOutcome::Ready(links),
        Err(message) => AnalysisOutcome::Failed(format!("{message} Using syntax only.")),
    }
}

#[cfg(any(test, feature = "analysis-worker"))]
fn limits_enforced(memory: &str, pids: &str, cpu: &str) -> bool {
    let Some((quota, period)) = cpu.trim().split_once(' ') else {
        return false;
    };
    matches!((quota.parse::<u64>(),period.parse::<u64>()), (Ok(q),Ok(p)) if q > 0 && q <= p.saturating_mul(2))
        && matches!(memory.trim().parse::<u64>(), Ok(1..=2_147_483_648))
        && matches!(pids.trim().parse::<u32>(), Ok(1..=128))
}

#[cfg(feature = "analysis-worker")]
fn stage(root: &std::path::Path, files: &[(String, String)]) -> std::io::Result<()> {
    use std::fmt::Write as _;
    use std::fs;
    use std::io;
    fs::create_dir(root)?;
    for (path, text) in files {
        let dest = root.join(path);
        fs::create_dir_all(
            dest.parent()
                .ok_or_else(|| io::Error::other("missing parent"))?,
        )?;
        fs::write(dest, text)?;
    }
    // Only known literal paths enter the manifest. No package config,
    // dependencies, build scripts or toolchain overrides from the repository.
    let mut manifest = String::from(
        "[package]\nname='reviewable_snapshot'\nversion='0.0.0'\nedition='2024'\nbuild=false\nautobins=false\nautolib=false\n",
    );
    for (section, candidates) in [
        ("[lib]", ["src/lib.rs", "lib.rs"]),
        ("[[bin]]\nname='main'", ["src/main.rs", "main.rs"]),
    ] {
        if let Some(path) = candidates.iter().find(|path| root.join(path).is_file()) {
            writeln!(manifest, "{section}\npath='{path}'").map_err(io::Error::other)?;
        }
    }
    fs::write(root.join("Cargo.toml"), manifest)?;
    Ok(())
}

/// Run the worker protocol inside the dedicated Linux image.
///
/// # Errors
/// Returns an error if staging or analysis fails.
#[cfg(feature = "analysis-worker")]
pub fn worker_main() -> std::io::Result<()> {
    use std::fs;
    use std::io;
    use std::path::Path;
    let status = fs::read_to_string("/proc/self/status")?;
    if !status.lines().any(|line| line == "NoNewPrivs:\t1")
        || !status.lines().any(|line| line == "Seccomp:\t2")
        || !limits_enforced(
            &fs::read_to_string("/sys/fs/cgroup/memory.max")?,
            &fs::read_to_string("/sys/fs/cgroup/pids.max")?,
            &fs::read_to_string("/sys/fs/cgroup/cpu.max")?,
        )
    {
        return Err(io::Error::other(
            "missing process isolation or resource limits",
        ));
    }
    let mut input = Vec::new();
    io::stdin()
        .take(32 * 1024 * 1024 + 1)
        .read_to_end(&mut input)?;
    if input.len() > MAX_INPUT {
        return Err(io::Error::other("input too large"));
    }
    let (files, queries): (Vec<(String, String)>, Vec<AnalysisQuery>) =
        serde_json::from_slice(&input)?;
    if !valid_snapshot(&files) {
        return Err(io::Error::other("invalid snapshot"));
    }
    let root = Path::new("/tmp/reviewable-source");
    stage(root, &files)?;
    let links = super::drive(
        Path::new("/usr/local/cargo/bin/rust-analyzer"),
        root,
        &files,
        &queries,
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .map_err(|_| io::Error::other("analysis failed"))?;
    serde_json::to_writer(io::stdout(), &links)?;
    Ok(())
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
        assert!(limits_enforced("2147483648\n", "128\n", "200000 100000\n"));
        assert!(!limits_enforced("17179869184", "max", "400000 100000"));
        assert!(!limits_enforced("max", "128", "200000 100000"));
        assert!(!limits_enforced("1024", "128", "max 100000"));
    }

    #[test]
    fn local_only_no_host_mount_or_automatic_pull() {
        let docker = Docker {
            binary: std::env::current_exe().unwrap(),
            endpoint: "unix:///var/run/docker.sock".into(),
        };
        let id = "a".repeat(64);
        assert!(digest(&id));
        assert!(!digest("latest"));
        let cmd = docker.create(&format!("sha256:{id}"));
        let args: Vec<_> = cmd.get_args().map(|v| v.to_str().unwrap()).collect();
        for arg in [
            "--read-only",
            "--network=none",
            "--pull=never",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--user=65534:65534",
            "--pids-limit=128",
            "--memory=2g",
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
            run(&files, &queries, &AtomicBool::new(true)),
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
        let result = analyze(&files, &queries, &AtomicBool::new(false)).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].target_file, "src/item.rs");
        assert_eq!(result[0].target_line, 1);
    }
}
