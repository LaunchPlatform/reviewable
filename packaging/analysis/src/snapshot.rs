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
    if snapshot_kind(files) == super::AnalyzerKind::Swift {
        return swift_database(root, files);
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
