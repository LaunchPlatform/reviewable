//! Local CLI preferences. Never deserialize an approved Installation.
use super::{
    Agent, AtomicBool, Checkout, Installation, Ordering, Path, PathBuf, binary, fallback_dirs, find,
};
use serde::{Deserialize, Serialize};
use std::fs;
pub(super) mod login;

const STORAGE: &str = "Cannot access private CLI preferences. Use approval for this window.";
const MISSING: &str = "Saved CLI unavailable or unsafe. Forget it to search PATH again.";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Record {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    login: Option<String>,
    provider: String,
    entry: PathBuf,
    target: PathBuf,
    identity: super::Identity,
}
impl From<&Installation> for Record {
    fn from(cli: &Installation) -> Self {
        Self {
            login: None,
            provider: binary(cli.agent).to_owned(),
            entry: cli.entry.clone(),
            target: cli.target.clone(),
            identity: cli.identity,
        }
    }
}

fn directory() -> Result<PathBuf> {
    directories::ProjectDirs::from("io.amendable", "Amendable", "reviewable")
        .map(|d| d.data_local_dir().join("cli-approvals"))
        .ok_or(STORAGE)
}

// Check existing ancestors before creating anything. A checkout must never
// provide an approval file, even via an application data directory symlink.
fn location(dir: &Path, root: &Checkout, agent: Agent) -> Result<PathBuf> {
    let root = root.boundary().map_err(|()| STORAGE)?;
    if !dir.is_absolute()
        || root.contains(dir)
        || dir
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(STORAGE);
    }
    for parent in dir.ancestors() {
        match parent.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(STORAGE),
            Ok(meta) => {
                if parent == dir && !meta.is_dir() {
                    return Err(STORAGE);
                }
                let actual = parent.canonicalize().map_err(|_| STORAGE)?;
                root.outside(parent).map_err(|()| STORAGE)?;
                if !actual.is_dir() {
                    return Err(STORAGE);
                }
                #[cfg(unix)]
                crate::worker::check_installation(&actual).map_err(|_| STORAGE)?;
            }
        }
    }
    Ok(dir.join(format!("{}.json", binary(agent))))
}

fn load(dir: &Path, root: &Checkout, agent: Agent) -> Option<Record> {
    let file = location(dir, root, agent).ok()?;
    let meta = file.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 65536 {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != rustix::process::geteuid().as_raw()
            || meta.mode() & 0o077 != 0
            || meta.nlink() != 1
        {
            return None;
        }
    }
    let file = fs::File::open(file).ok()?;
    #[cfg(windows)]
    if winapi_util::file::information(&file)
        .ok()?
        .number_of_links()
        != 1
    {
        return None;
    }
    let record: Record = serde_json::from_reader(std::io::BufReader::new(file)).ok()?;
    (record.provider == binary(agent)).then_some(record)
}

impl Record {
    fn matches(&self, cli: &Installation) -> bool {
        let mut other = Self::from(cli);
        other.login.clone_from(&self.login);
        *self == other
    }
}

/// A preferred file can be missing or unsafe. Keep the forget action available.
#[derive(Debug)]
pub struct Discovery {
    /// True when the selected path is the stored preference.
    pub preferred: bool,
    /// Inspected file, or a display-safe reason it cannot be used.
    pub candidate: Result<Installation>,
}

/// Inspect a manual choice, otherwise the saved preference, then PATH and desktop fallbacks.
#[must_use]
pub fn discover(
    agent: Agent,
    custom: Option<PathBuf>,
    root: &Checkout,
    cancel: &AtomicBool,
) -> Discovery {
    let saved = directory().ok().and_then(|dir| load(&dir, root, agent));
    select(agent, custom, root, cancel, saved.as_ref())
}

fn select(
    agent: Agent,
    custom: Option<PathBuf>,
    root: &Checkout,
    cancel: &AtomicBool,
    saved: Option<&Record>,
) -> Discovery {
    let preferred = saved.is_some_and(|r| custom.as_ref().is_none_or(|p| p == &r.entry));
    let candidate = if cancel.load(Ordering::Relaxed) {
        Err("Cancelled")
    } else if let Some(path) = custom.or_else(|| saved.map(|r| r.entry.clone())) {
        Installation::inspect(agent, path, root)
            .map(|mut cli| {
                if saved.is_some_and(|s| s.matches(&cli)) {
                    cli.approve();
                }
                cli
            })
            .map_err(|e| if preferred { MISSING } else { e })
    } else {
        find(
            agent,
            root,
            &std::env::var_os("PATH").unwrap_or_default(),
            fallback_dirs(),
            cancel,
        )
    };
    Discovery {
        preferred,
        candidate,
    }
}

/// Persist an explicit choice after inspecting the file again on the worker.
///
/// # Errors
/// Refuses changed executables or unsafe storage locations.
pub fn remember(cli: &Installation, root: &Checkout, cancel: &AtomicBool) -> Result<Installation> {
    save(&directory()?, cli, root, cancel)
}

fn save(
    dir: &Path,
    cli: &Installation,
    root: &Checkout,
    cancel: &AtomicBool,
) -> Result<Installation> {
    let mut current = Installation::inspect(cli.agent, cli.entry.clone(), root)?;
    let record = Record::from(&current);
    if record != Record::from(cli) {
        return Err("CLI changed. Check the installation again.");
    }
    location(dir, root, cli.agent)?;
    fs::create_dir_all(dir).map_err(|_| STORAGE)?;
    location(dir, root, cli.agent)?;
    let _guard = lock(dir)?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled");
    }
    login::delete(dir, root, cli.agent)?;
    // Both the directory lock and a keyring prompt can outlive a checkout.
    let path = location(dir, root, cli.agent)?;
    if Installation::inspect(cli.agent, cli.entry.clone(), root)? != current {
        return Err("CLI changed. Check the installation again.");
    }
    write(&path, &record)?;
    current.approve();
    Ok(current)
}

fn lock(dir: &Path) -> Result<fs::File> {
    // Windows cannot open a directory as a regular file for locking.
    #[cfg(windows)]
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("approvals.lock"))
        .map_err(|_| STORAGE)?;
    #[cfg(not(windows))]
    let file = fs::File::open(dir).map_err(|_| STORAGE)?;
    file.lock().map_err(|_| STORAGE)?;
    Ok(file)
}

fn write(path: &Path, record: &Record) -> Result<()> {
    let dir = path.parent().ok_or(STORAGE)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|_| STORAGE)?;
    serde_json::to_writer(&mut temp, &record).map_err(|_| STORAGE)?;
    temp.persist(path).map_err(|_| STORAGE)?;
    Ok(())
}

/// Clear the selected provider's preference without touching the executable.
///
/// # Errors
/// Refuses unsafe locations or failed writes.
pub fn forget(agent: Agent, root: &Checkout) -> Result<()> {
    clear(&directory()?, root, agent)
}

fn clear(dir: &Path, root: &Checkout, agent: Agent) -> Result<()> {
    location(dir, root, agent)?;
    if !dir.exists() {
        return Ok(());
    }
    let _guard = lock(dir)?;
    login::delete(dir, root, agent)?;
    match fs::remove_file(location(dir, root, agent)?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(STORAGE),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn saved_choice_survives_reload_but_never_follows_a_package_upgrade() {
        let temp = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .unwrap();
        let dir = temp.path().join("preferences");
        let entry = temp.path().join("my-cli");
        let first = temp.path().join("v1");
        let second = temp.path().join("v2");
        let root = Checkout::default();
        for path in [&first, &second] {
            fs::write(path, "offline").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        symlink(&first, &entry).unwrap();
        let cancel = AtomicBool::new(false);
        for agent in [Agent::Codex, Agent::GrokBuild] {
            let cli = Installation::inspect(agent, entry.clone(), &root).unwrap();
            assert!(!cli.approved());
            save(&dir, &cli, &root, &cancel).unwrap();
            let reload = |custom| {
                select(
                    agent,
                    custom,
                    &root,
                    &cancel,
                    load(&dir, &root, agent).as_ref(),
                )
            };
            let saved = reload(None);
            assert!(saved.preferred);
            assert!(saved.candidate.unwrap().approved());
            let manual = reload(Some(second.clone()));
            assert!(!manual.preferred && !manual.candidate.unwrap().approved());
            root.update(Some(temp.path()));
            assert!(load(&dir, &root, agent).is_none());
            assert!(clear(&dir, &root, agent).is_err());
            root.update(None);
            let marker = dir.join(".git");
            fs::create_dir(&marker).unwrap();
            fs::write(marker.join("HEAD"), "ref: refs/heads/main").unwrap();
            assert!(load(&dir, &root, agent).is_none());
            assert!(save(&dir, &cli, &root, &cancel).is_err());
            fs::remove_file(marker.join("HEAD")).unwrap();
            fs::remove_dir(marker).unwrap();
            assert!(reload(None).candidate.unwrap().approved());
            fs::remove_file(&entry).unwrap();
            assert_eq!(reload(None).candidate, Err(MISSING));
            symlink(&second, &entry).unwrap();
            assert!(!reload(None).candidate.unwrap().approved());
            assert!(save(&dir, &cli, &root, &cancel).is_err());
            clear(&dir, &root, agent).unwrap();
            assert!(load(&dir, &root, agent).is_none());
            assert!(entry.is_file());
            fs::remove_file(&entry).unwrap();
            symlink(&first, &entry).unwrap();
        }
    }

    #[test]
    fn unsafe_preference_locations_and_cross_provider_records_cannot_grant_trust() {
        let temp = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .unwrap();
        let root = temp.path().join("repo");
        let dir = temp.path().join("prefs");
        let path = temp.path().join("custom");
        fs::create_dir(&root).unwrap();
        fs::write(&path, "fixture").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let checkout = Checkout::from(root.as_path());
        let cli = Installation::inspect(Agent::Codex, path, &checkout).unwrap();
        let cancel = AtomicBool::new(false);
        symlink(&root, &dir).unwrap();
        assert!(save(&dir, &cli, &checkout, &cancel).is_err());
        assert!(fs::read_dir(&root).unwrap().next().is_none());
        fs::remove_file(&dir).unwrap();
        save(&dir, &cli, &checkout, &cancel).unwrap();
        let file = location(&dir, &checkout, Agent::Codex).unwrap();
        fs::copy(&file, location(&dir, &checkout, Agent::GrokBuild).unwrap()).unwrap();
        assert!(load(&dir, &checkout, Agent::GrokBuild).is_none());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(load(&dir, &checkout, Agent::Codex).is_none());
    }
}

#[cfg(all(windows, test))]
#[test]
fn windows_approval_survives_reload_until_executable_changes() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("preferences");
    let path = temp.path().join("custom.EXE");
    fs::write(&path, "first").unwrap();
    let root = Checkout::default();
    let cancel = AtomicBool::new(false);
    let agent = Agent::Codex;
    let cli = Installation::inspect(agent, path.clone(), &root).unwrap();
    save(&dir, &cli, &root, &cancel).expect("persist approval");
    let reload = || {
        let saved = load(&dir, &root, agent).expect("load approval");
        select(agent, None, &root, &cancel, Some(&saved))
            .candidate
            .unwrap()
    };
    assert!(reload().approved());
    fs::write(&path, "other").unwrap();
    assert!(!reload().approved());
    clear(&dir, &root, agent).unwrap();
    assert!(load(&dir, &root, agent).is_none());
}

#[cfg(all(test, windows))]
#[test]
fn windows_rejects_hard_linked_approval() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("preferences");
    let exe = temp.path().join("codex.exe");
    fs::write(&exe, "offline").unwrap();
    let root = Checkout::default();
    let agent = Agent::Codex;
    let cli = Installation::inspect(agent, exe, &root).unwrap();
    save(&dir, &cli, &root, &AtomicBool::new(false)).unwrap();
    let record = dir.join("codex.json");
    assert!(load(&dir, &root, agent).is_some());
    fs::hard_link(record, temp.path().join("alias")).unwrap();
    assert!(load(&dir, &root, agent).is_none());
}
