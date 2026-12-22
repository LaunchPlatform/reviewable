//! The complete build context is embedded in the app. The only override
//! lives in the user's configuration directory.
use super::{Runtime, digest, exchange};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

const RECIPE: &[u8] = include_bytes!("../../../packaging/analysis/Dockerfile");
use crate::analysis::AnalyzerKind;

fn recipe(kind: AnalyzerKind) -> (&'static str, &'static [u8]) {
    match kind {
        AnalyzerKind::Rust => ("Containerfile", RECIPE),
        AnalyzerKind::Swift => (
            "Swift.Containerfile",
            include_bytes!("../../../packaging/analysis/Swift.Containerfile"),
        ),
    }
}

const SOURCES: &[(&str, &[u8])] = &[
    (
        "Cargo.toml",
        include_bytes!("../../../packaging/analysis/Cargo.toml"),
    ),
    (
        "Cargo.lock",
        include_bytes!("../../../packaging/analysis/Cargo.lock"),
    ),
    (
        "src/main.rs",
        include_bytes!("../../../packaging/analysis/src/main.rs"),
    ),
    (
        "src/client.rs",
        include_bytes!("../../../packaging/analysis/src/client.rs"),
    ),
    (
        "src/wire.rs",
        include_bytes!("../../../packaging/analysis/src/wire.rs"),
    ),
    (
        "src/snapshot.rs",
        include_bytes!("../../../packaging/analysis/src/snapshot.rs"),
    ),
];
fn config() -> io::Result<PathBuf> {
    let dir = crate::settings::settings_path()
        .filter(|p| p.is_absolute())
        .and_then(|p| p.parent().map(Path::to_owned))
        .ok_or_else(|| io::Error::other("Missing user config directory"))?;
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn read(dir: &Path, name: &str) -> io::Result<Vec<u8>> {
    let mut bytes = vec![];
    crate::worktree::open_regular(dir, name)?
        .take(65537)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(io::Error::other("Config file exceeds 64 KiB"));
    }
    Ok(bytes)
}

fn export(dir: &Path, kind: AnalyzerKind) -> io::Result<PathBuf> {
    let (name, bytes) = recipe(kind);
    let path = dir.join(name);
    match fs::File::create_new(&path) {
        Ok(mut file) => file.write_all(bytes)?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            read(dir, name)?;
        }
        Err(e) => return Err(e),
    }
    Ok(path)
}

pub(crate) fn edit(kind: AnalyzerKind) -> io::Result<String> {
    let path = export(&config()?, kind)?;
    #[cfg(windows)]
    let editor = r"C:\Windows\System32\notepad.exe";
    #[cfg(target_os = "macos")]
    let editor = "/usr/bin/open";
    #[cfg(not(any(windows, target_os = "macos")))]
    let editor = "/usr/bin/xdg-open";
    let mut cmd = std::process::Command::new(editor);
    #[cfg(target_os = "macos")]
    cmd.arg("-t");
    let mut child = cmd
        .arg(&path)
        .current_dir(config()?)
        .spawn()
        .map_err(|e| io::Error::other(format!("Open {} manually. {e}", path.display())))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(format!(
        "Editing {}. Changes apply to the next build.",
        path.display()
    ))
}

fn stage(dir: &Path, recipe: &[u8], runtime: &Runtime, crates: &str) -> io::Result<String> {
    let mut hash = Sha256::new();
    hash.update(match runtime.engine {
        super::Engine::Podman => b"podman",
        super::Engine::Docker => b"docker",
    });
    hash.update(runtime.endpoint.as_bytes());
    if let Some(m) = &runtime.machine {
        for field in [&m.name, &m.uri, &m.identity] {
            hash.update([0]);
            hash.update(field.as_bytes());
        }
    }
    fs::create_dir_all(dir.join("src"))?;
    if !crates.is_empty() {
        let script = include_str!("../../../packaging/analysis/vendor.sh").replace("\r\n", "\n");
        fs::write(dir.join("prepare.sh"), &script)?;
        fs::write(dir.join("crates"), crates)?;
        hash.update(script);
        hash.update(crates);
    }
    for (name, bytes) in SOURCES.iter().copied().chain([("Containerfile", recipe)]) {
        hash.update(name);
        hash.update(bytes.len().to_le_bytes());
        hash.update(bytes);
        fs::write(dir.join(name), bytes)?;
    }
    let mut key = String::from("worker-");
    for byte in hash.finalize() {
        let _ = write!(key, "{byte:02x}");
    }
    key.push_str(".id");
    Ok(key)
}

fn image_id(bytes: &[u8]) -> Option<String> {
    let id = std::str::from_utf8(bytes).ok()?.trim();
    let hex = id.strip_prefix("sha256:").unwrap_or(id);
    digest(hex).then(|| format!("sha256:{hex}"))
}

pub(super) fn ensure(
    engine: &Runtime,
    kind: AnalyzerKind,
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
) -> Result<String, &'static str> {
    let dir = config().map_err(|_| "Cannot open user config directory.")?;
    ensure_in(engine, kind, cancel, log, &dir, "")
}

pub(super) fn workspace(
    engine: &Runtime,
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
    crates: &str,
) -> Result<String, &'static str> {
    let dir = config().map_err(|_| "Cannot open user config directory.")?;
    ensure_in(engine, AnalyzerKind::Rust, cancel, log, &dir, crates)
}

pub(super) fn ensure_in(
    engine: &Runtime,
    kind: AnalyzerKind,
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
    dir: &Path,
    crates: &str,
) -> Result<String, &'static str> {
    let (name, default) = recipe(kind);
    let recipe = match read(dir, name) {
        Ok(custom) => {
            log(&format!("Using your custom {name}."));
            custom
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => default.to_vec(),
        Err(_) => return Err("Check permissions and size of the custom Containerfile."),
    };
    let temp = tempfile::tempdir().map_err(|_| "Cannot create private build directory.")?;
    let context = temp.path().join("context");
    let recipe = super::registry::recipe(recipe, crates);
    let key =
        stage(&context, &recipe, engine, crates).map_err(|_| "Cannot stage worker build files.")?;
    if let Some(id) = read(dir, &key).ok().and_then(|b| image_id(&b))
        && exchange(
            engine
                .command()
                .args(["image", "inspect", "--format", "{{.Id}}", &id]),
            vec![],
            128,
            15,
            cancel,
            &|_| {},
        )
        .and_then(|b| image_id(&b))
        .as_ref()
            == Some(&id)
    {
        log("Using cached worker image.");
        return Ok(id);
    }
    if !crates.is_empty() {
        log(&format!(
            "Preparing {} checksum-verified crates.io packages in a separate build stage.",
            crates.lines().count()
        ));
    }
    log(&format!(
        "Building the {kind:?} worker locally. Downloading pinned tools and dependencies may take several minutes."
    ));
    let iid = temp.path().join("image.id");
    exchange(
        engine
            .command()
            .args(["build", "--iidfile"])
            .arg(&iid)
            .arg("-f")
            .arg(context.join("Containerfile"))
            .arg(&context),
        vec![],
        8 * 1024 * 1024,
        1200,
        cancel,
        log,
    )
    .ok_or(
        "Worker build failed or timed out. Check registry access, disk space and Containerfile.",
    )?;
    let id = read(temp.path(), "image.id")
        .ok()
        .and_then(|b| image_id(&b))
        .ok_or("Invalid worker image ID.")?;
    if tempfile::NamedTempFile::new_in(dir)
        .and_then(|mut f| {
            f.write_all(id.as_bytes())?;
            f.persist(dir.join(key))?;
            Ok(())
        })
        .is_err()
    {
        log("Could not cache the image ID. The next run will rebuild.");
    }
    log("Worker image built locally.");
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn context_is_embedded_and_custom_edits_change_cache_key() {
        let temp = tempfile::tempdir().unwrap();
        let path = export(temp.path(), AnalyzerKind::Rust).unwrap();
        assert_eq!(fs::read(&path).unwrap(), RECIPE);
        fs::write(&path, "FROM scratch").unwrap();
        export(temp.path(), AnalyzerKind::Rust).unwrap();
        let custom = read(temp.path(), "Containerfile").unwrap();
        let dir = temp.path().join("context");
        let mut runtime = Runtime {
            engine: super::super::Engine::Podman,
            binary: std::env::current_exe().unwrap(),
            endpoint: String::new(),
            machine: Some(super::super::machine::fixture()),
            #[cfg(windows)]
            _executable: None,
        };
        let first = stage(&dir, RECIPE, &runtime, "").unwrap();
        runtime.machine.as_mut().unwrap().name = "another".into();
        assert_ne!(first, stage(&dir, RECIPE, &runtime, "").unwrap());
        runtime.machine = None;
        let local = stage(&dir, RECIPE, &runtime, "").unwrap();
        runtime.engine = super::super::Engine::Docker;
        let docker = stage(&dir, RECIPE, &runtime, "").unwrap();
        assert_ne!(local, docker);
        let locked = stage(&dir, RECIPE, &runtime, "demo 1.0.0 hash\n").unwrap();
        assert_ne!(locked, docker);
        assert_ne!(
            locked,
            stage(&dir, RECIPE, &runtime, "demo 2.0.0 hash\n").unwrap()
        );
        assert_ne!(docker, stage(&dir, &custom, &runtime, "").unwrap());
        assert_eq!(
            fs::read(dir.join("Containerfile")).unwrap(),
            b"FROM scratch"
        );
        assert!(image_id(b"reviewable:latest").is_none());
        assert_eq!(
            image_id("a".repeat(64).as_bytes()).unwrap(),
            format!("sha256:{}", "a".repeat(64))
        );
    }
}
