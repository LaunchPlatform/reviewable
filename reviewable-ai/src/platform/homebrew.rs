//! Homebrew's default macOS layout. Homebrew checks itself out with Git at
//! `/opt/homebrew` and makes shared directories writable by `admin`.

use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The macOS `admin` group. Its members can already administer the machine.
const ADMIN: u32 = 80;

/// Directories that hold installed packages and the links to them.
/// `lib` holds global npm packages. Homebrew's own sources stay excluded.
const PACKAGES: [&str; 5] = ["Caskroom", "Cellar", "bin", "lib", "opt"];

/// Where Homebrew's own repository and shared directories are trusted.
pub(super) struct Homebrew {
    /// Prefix that Homebrew itself checks out with Git.
    prefix: PathBuf,
    group: u32,
}

impl Homebrew {
    pub(super) fn system() -> Option<Self> {
        #[cfg(test)]
        if let Some(fixture) = tests::fixture() {
            return Some(fixture);
        }
        cfg!(target_os = "macos").then(Self::apple_silicon)
    }

    fn apple_silicon() -> Self {
        Self {
            prefix: "/opt/homebrew".into(),
            group: ADMIN,
        }
    }

    pub(super) fn is_repository(&self, dir: &Path) -> bool {
        dir == self.prefix
    }

    /// Whether `path` enters Homebrew's sources or Git data.
    pub(super) fn excludes(&self, path: &Path) -> bool {
        path.parent() == Some(&self.prefix) && !Self::is_package_dir(path)
    }

    fn is_package_dir(path: &Path) -> bool {
        path.file_name()
            .is_some_and(|name| PACKAGES.iter().any(|dir| name == *dir))
    }

    /// Whether `admin` may write to `dir`, an ancestor of `binary`.
    pub(super) fn shares(&self, binary: &Path, dir: &Path, meta: &Metadata) -> bool {
        let installed = dir.strip_prefix(&self.prefix).is_ok_and(|inner| {
            inner
                .components()
                .next()
                .is_none_or(|top| Self::is_package_dir(Path::new(top.as_os_str())))
        });
        // Approval covers only the binary. Keep the directory that holds
        // its helper executables private to the owner.
        installed && meta.is_dir() && meta.gid() == self.group && binary.parent() != Some(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CliProvider;
    use crate::installation::{Checkout, Installation, probe};
    use std::cell::RefCell;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::sync::atomic::AtomicBool;

    thread_local! {
        static FIXTURE: RefCell<Option<(PathBuf, u32)>> = const { RefCell::new(None) };
    }

    pub(super) fn fixture() -> Option<Homebrew> {
        FIXTURE.with_borrow(|fixture| {
            fixture.as_ref().map(|(prefix, group)| Homebrew {
                prefix: prefix.clone(),
                group: *group,
            })
        })
    }

    struct Layout {
        _dir: tempfile::TempDir,
        root: PathBuf,
        prefix: PathBuf,
        entry: PathBuf,
        binary: PathBuf,
    }

    fn mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
    }

    fn repository(dir: &Path) {
        fs::create_dir(dir.join(".git")).expect("git dir");
        fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").expect("HEAD");
    }

    /// Mirrors `brew install --cask codex` on Apple silicon.
    fn layout() -> Layout {
        let dir = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .expect("fixture directory");
        let root = dir.path().canonicalize().expect("canonical");
        let prefix = root.join("homebrew");
        let cask = prefix.join("Caskroom/codex/1.0/bin");
        fs::create_dir_all(&cask).expect("cask");
        fs::create_dir(prefix.join("bin")).expect("bin");
        repository(&prefix);
        for shared in [prefix.clone(), prefix.join("Caskroom"), prefix.join("bin")] {
            mode(&shared, 0o775);
        }
        let binary = cask.join("codex");
        fs::write(
            &binary,
            "#!/bin/sh\nread -r init\necho '{\"id\":1,\"result\":{\"userAgent\":\"reviewable/0.180.0\",\"codexHome\":\"'\"$HOME\"'\"}}'\nread -r done\n",
        )
        .expect("binary");
        mode(&binary, 0o755);
        let entry = prefix.join("bin/codex");
        symlink(&binary, &entry).expect("link");
        let group = prefix.metadata().expect("metadata").gid();
        FIXTURE.set(Some((prefix.clone(), group)));
        Layout {
            _dir: dir,
            root,
            prefix,
            entry,
            binary,
        }
    }

    fn inspect(entry: &Path) -> Result<Installation, &'static str> {
        Installation::inspect(CliProvider::Codex, entry.into(), &Checkout::default())
    }

    #[test]
    fn homebrew_trusts_only_the_apple_silicon_prefix_and_admin_group() {
        let brew = Homebrew::apple_silicon();
        assert_eq!(brew.group, 80);
        assert!(brew.is_repository(Path::new("/opt/homebrew")));
        assert!(!brew.is_repository(Path::new("/usr/local")));
        assert!(!brew.is_repository(Path::new("/opt/homebrew/Cellar")));
        assert!(!brew.excludes(Path::new("/opt/homebrew/Caskroom")));
        assert!(!brew.excludes(Path::new("/opt/homebrew/lib")));
        assert!(brew.excludes(Path::new("/opt/homebrew/Library")));
        assert!(brew.excludes(Path::new("/opt/homebrew/.git")));
        assert!(!brew.excludes(Path::new("/opt/other")));
    }

    #[test]
    fn homebrew_cask_can_be_approved_and_launched() {
        let brew = layout();
        let root = Checkout::default();
        let mut cli = inspect(&brew.entry).unwrap();
        assert_eq!(cli.target(), brew.binary);
        assert!(!cli.approved());
        cli.approve();
        assert_eq!(
            probe(&cli, &root, &AtomicBool::new(false)).as_deref(),
            Ok("Codex App Server 0.180.0 responded.")
        );
        let process = cli.launch(&root, &AtomicBool::new(false)).unwrap();
        let elsewhere = brew.root.join("project");
        fs::create_dir(&elsewhere).unwrap();
        root.update(Some(&elsewhere));
        assert_eq!(process.paths.check(), Ok(()));
        root.update(Some(&brew.prefix));
        assert!(
            process.paths.check().is_err(),
            "open checkout stays excluded"
        );
    }

    #[test]
    fn homebrew_exception_stays_inside_its_shared_directories() {
        let brew = layout();
        let shared = brew.prefix.join("Caskroom");
        assert!(inspect(&brew.entry).is_ok());

        mode(&shared, 0o777);
        assert!(inspect(&brew.entry).is_err(), "world-writable directory");
        mode(&shared, 0o775);

        mode(&brew.binary, 0o775);
        assert!(inspect(&brew.entry).is_err(), "group-writable binary");
        mode(&brew.binary, 0o755);

        mode(&brew.root, 0o770);
        assert!(inspect(&brew.entry).is_err(), "directory above the prefix");
        mode(&brew.root, 0o700);

        let group = shared.metadata().unwrap().gid();
        FIXTURE.set(Some((brew.prefix.clone(), group.wrapping_add(1))));
        assert!(inspect(&brew.entry).is_err(), "another group");
        FIXTURE.set(Some((brew.prefix.clone(), group)));

        assert!(
            !crate::platform::approval_directory(&brew.prefix.join("bin")),
            "approval storage"
        );

        let boundary = Checkout::default().boundary().unwrap();
        assert!(boundary.outside(&brew.binary).is_err(), "storage checkout");

        repository(&brew.root);
        assert!(inspect(&brew.entry).is_err(), "repository above the prefix");
        fs::remove_dir_all(brew.root.join(".git")).unwrap();

        let git = brew.prefix.join(".git");
        fs::rename(&git, brew.root.join("moved")).unwrap();
        fs::write(&git, "gitdir: ../moved\n").unwrap();
        assert!(inspect(&brew.entry).is_err(), "worktree pointer file");
        fs::remove_file(&git).unwrap();
        fs::rename(brew.root.join("moved"), &git).unwrap();
        assert!(inspect(&brew.entry).is_ok());

        repository(&shared.join("codex"));
        assert!(inspect(&brew.entry).is_err(), "nested repository");
    }

    #[test]
    fn homebrew_formula_resolves_through_relative_links() {
        let brew = layout();
        let keg = brew.prefix.join("Cellar/codex/1.0/bin");
        fs::create_dir_all(&keg).unwrap();
        fs::create_dir(brew.prefix.join("opt")).unwrap();
        mode(&brew.prefix.join("Cellar"), 0o775);
        let binary = keg.join("codex");
        fs::copy(&brew.binary, &binary).unwrap();
        symlink("../Cellar/codex/1.0", brew.prefix.join("opt/codex")).unwrap();
        fs::remove_file(&brew.entry).unwrap();
        symlink("../opt/codex/bin/codex", &brew.entry).unwrap();
        assert_eq!(inspect(&brew.entry).unwrap().target(), binary);
    }

    #[test]
    fn homebrew_exception_excludes_its_own_sources_and_shared_parents() {
        let brew = layout();
        for dir in ["Library/Homebrew", ".git/hooks"] {
            let dir = brew.prefix.join(dir);
            fs::create_dir_all(&dir).unwrap();
            let binary = dir.join("codex");
            fs::copy(&brew.binary, &binary).unwrap();
            assert!(inspect(&binary).is_err(), "{}", binary.display());
            fs::remove_file(&brew.entry).unwrap();
            symlink(&binary, &brew.entry).unwrap();
            assert!(
                inspect(&brew.entry).is_err(),
                "link to {}",
                binary.display()
            );
        }

        // Another administrator could add helper executables beside this file.
        fs::remove_file(&brew.entry).unwrap();
        fs::copy(&brew.binary, &brew.entry).unwrap();
        assert!(inspect(&brew.entry).is_err(), "shared parent directory");
    }
}
