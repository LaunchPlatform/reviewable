const MAX_INPUT: usize = 32 * 1024 * 1024;

const ROOTS: [&str; 4] = ["src/lib.rs", "src/main.rs", "lib.rs", "main.rs"];

pub(crate) fn swift_source(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    std::path::Path::new(name)
        .extension()
        .is_some_and(|ext| ext == "swift")
        && name != "Package.swift"
        && !name.starts_with("Package@swift-")
}

pub(super) fn snapshot_kind(files: &[(String, String)]) -> super::AnalyzerKind {
    if files.first().is_some_and(|(path, _)| swift_source(path)) {
        super::AnalyzerKind::Swift
    } else {
        super::AnalyzerKind::Rust
    }
}

fn valid_path(path: &str, kind: super::AnalyzerKind) -> bool {
    let source = match kind {
        super::AnalyzerKind::Swift => swift_source(path),
        super::AnalyzerKind::Rust => std::path::Path::new(path)
            .extension()
            .is_some_and(|ext| ext == "rs"),
    };
    source
        && path.len() <= 1024
        && !path.contains(['\\', ':', '\0'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && part.len() <= 255)
}

// Workspace mode frames source and Cargo inputs separately. Never accept
// .cargo/config, a toolchain override, or arbitrary files in the second list.
type TextFiles = [(String, String)];

fn valid_workspace(files: &TextFiles, cargo: &TextFiles) -> bool {
    if cargo.is_empty() {
        return valid_snapshot(files) && snapshot_kind(files) == super::AnalyzerKind::Rust;
    }
    let mut seen = HashSet::new();
    let mut remaining = MAX_INPUT;
    let mut accept = |path: &str, text: &str| {
        let Some(left) = remaining.checked_sub(path.len() + text.len()) else {
            return false;
        };
        remaining = left;
        seen.insert(path.to_owned())
    };
    !files.is_empty()
        && files.len() + cargo.len() <= 4096
        && files
            .iter()
            .all(|(p, t)| valid_path(p, super::AnalyzerKind::Rust) && accept(p, t))
        && cargo.iter().any(|(p, _)| p == "Cargo.toml")
        && cargo.iter().all(|(p, t)| {
            let valid = p == "Cargo.toml"
                || p == "Cargo.lock"
                || p.strip_suffix("/Cargo.toml").is_some_and(|dir| {
                    valid_path(&format!("{dir}/lib.rs"), super::AnalyzerKind::Rust)
                });
            valid && accept(p, t)
        })
}

fn valid_snapshot(files: &[(String, String)]) -> bool {
    let kind = snapshot_kind(files);
    let mut seen = HashSet::new();
    let mut remaining = MAX_INPUT;
    files.len() <= 4096
        && files.iter().all(|(path, text)| {
            let Some(left) = remaining.checked_sub(path.len() + text.len()) else {
                return false;
            };
            remaining = left;
            valid_path(path, kind) && seen.insert(path.as_str())
        })
        && (kind == super::AnalyzerKind::Swift || ROOTS.iter().any(|root| seen.contains(root)))
}

#[cfg(any(test, feature = "analysis-worker"))]
fn swap_disabled(value: Option<&str>) -> bool {
    value.is_some_and(|s| s.trim() == "0")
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
pub(super) fn stage(root: &std::path::Path, files: &[(String, String)]) -> std::io::Result<()> {
    write_files(root, files)?;
    if files.iter().any(|(p, _)| p == "Cargo.toml") {
        return Ok(());
    }
    if snapshot_kind(files) == super::AnalyzerKind::Swift {
        return swift_database(root, files);
    }
    synthetic_manifest(root)
}

#[cfg(feature = "analysis-worker")]
fn write_files(root: &std::path::Path, files: &TextFiles) -> std::io::Result<()> {
    use std::{fs, io};
    fs::create_dir(root)?;
    for (path, text) in files {
        let dest = root.join(path);
        fs::create_dir_all(
            dest.parent()
                .ok_or_else(|| io::Error::other("missing parent"))?,
        )?;
        fs::write(dest, text)?;
    }
    Ok(())
}

#[cfg(feature = "analysis-worker")]
fn synthetic_manifest(root: &std::path::Path) -> std::io::Result<()> {
    use std::fmt::Write as _;
    use std::fs;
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
            writeln!(manifest, "{section}\npath='{path}'").map_err(std::io::Error::other)?;
        }
    }
    fs::write(root.join("Cargo.toml"), manifest)?;
    Ok(())
}

// SourceKit reads an argument array, never shell text. Absolute paths keep
// filenames from becoming flags or response files. Bound the expanded database.
#[cfg(feature = "analysis-worker")]
fn swift_database(root: &std::path::Path, files: &[(String, String)]) -> std::io::Result<()> {
    use std::io;
    let mut args = vec![
        std::path::PathBuf::from("/usr/bin/swiftc"),
        "-module-name".into(),
        "Reviewable".into(),
        "-typecheck".into(),
    ];
    args.extend(files.iter().map(|(name, _)| root.join(name)));
    let mut db = vec![b'['];
    for file in &args[4..] {
        if db.len() > 1 {
            db.push(b',');
        }
        serde_json::to_writer(
            &mut db,
            &serde_json::json!({"file":file,"directory":root,"arguments":args}),
        )?;
        if db.len() > MAX_INPUT / 2 {
            return Err(io::Error::other("Swift compilation database too large"));
        }
    }
    db.push(b']');
    std::fs::write(root.join("compile_commands.json"), db)
}

#[cfg(all(feature = "analysis-worker", target_os = "linux"))]
fn serve() -> std::io::Result<()> {
    type Files = Vec<(String, String)>;
    use std::os::unix::process::CommandExt;
    use std::{
        fs, io,
        path::Path,
        process::{Command, Stdio},
    };
    // The host waits for initialization before sending any more LSP frames.
    // Read exactly one length-prefixed snapshot before handing over stdin.
    let mut header = [0; 4];
    io::stdin().read_exact(&mut header)?;
    let size = usize::try_from(u32::from_be_bytes(header)).map_err(io::Error::other)?;
    if size > MAX_INPUT {
        return Err(io::Error::other("input too large"));
    }
    let mut bytes = vec![0; size];
    io::stdin().read_exact(&mut bytes)?;
    let (mut files, cargo): (Files, Files) = serde_json::from_slice(&bytes)?;
    if !valid_workspace(&files, &cargo) {
        return Err(io::Error::other("invalid workspace"));
    }
    let root = Path::new("/tmp/reviewable-source");
    files.extend(cargo);
    stage(root, &files)?;
    if Path::new("/opt/reviewable-vendor").is_dir() {
        fs::create_dir_all("/tmp/cargo")?;
        fs::write(
            "/tmp/cargo/config.toml",
            "[source.crates-io]\nreplace-with='locked'\n[source.locked]\ndirectory='/opt/reviewable-vendor'\n",
        )?;
    }
    let mut metadata = Command::new("/opt/rust/bin/cargo");
    metadata.args([
        "metadata",
        "--format-version=1",
        "--all-features",
        "--offline",
    ]);
    if root.join("Cargo.lock").is_file() {
        metadata.arg("--locked");
    }
    if !metadata
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?
        .success()
    {
        return Err(io::Error::other("offline Cargo metadata failed"));
    }
    // Acknowledge staging before the client sends any LSP bytes. Rust's
    // buffered stdin must not consume part of the first LSP request.
    io::stdout().write_all(b"READY\n")?;
    io::stdout().flush()?;
    Err(Command::new("/opt/rust/bin/rust-analyzer")
        .current_dir(root)
        .exec())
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
    // cgroup v2 accounts swap separately. An absent controller cannot
    // establish the requested no-swap policy, even on a swapless host.
    if !swap_disabled(
        fs::read_to_string("/sys/fs/cgroup/memory.swap.max")
            .ok()
            .as_deref(),
    ) {
        return Err(io::Error::other("missing or ineffective memory.swap.max"));
    }
    let read = |path| {
        fs::read_to_string(path)
            .map_err(|_| io::Error::other("missing process isolation or resource limits"))
    };
    let status = read("/proc/self/status")?;
    if !status.lines().any(|line| line == "NoNewPrivs:\t1")
        || !status.lines().any(|line| line == "Seccomp:\t2")
        || !limits_enforced(
            &read("/sys/fs/cgroup/memory.max")?,
            &read("/sys/fs/cgroup/pids.max")?,
            &read("/sys/fs/cgroup/cpu.max")?,
        )
    {
        return Err(io::Error::other(
            "missing process isolation or resource limits",
        ));
    }
    #[cfg(target_os = "linux")]
    if std::env::args().nth(1).as_deref() == Some("--lsp") {
        return serve();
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
        if snapshot_kind(&files) == super::AnalyzerKind::Swift {
            Path::new("/usr/bin/sourcekit-lsp")
        } else {
            Path::new("/opt/rust/bin/rust-analyzer")
        },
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
