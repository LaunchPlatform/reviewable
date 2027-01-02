//! The open checkout is an additional exclusion, never a source of CLI trust.
//! Only publish the path on the UI thread. Resolve it on the consuming worker.
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Window-local exclusion shared by setup workers, live processes and keyring updates.
#[derive(Clone, Debug, Default)]
pub struct Checkout(Arc<Mutex<State>>);

#[derive(Debug, Default)]
struct State {
    path: Option<PathBuf>,
    generation: u64,
}

impl Checkout {
    /// Publish a repository change without filesystem access.
    pub fn update(&self, path: Option<&Path>) {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.path.as_deref() != path {
            state.path = path.map(Path::to_owned);
            state.generation = state.generation.wrapping_add(1);
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .generation
    }

    pub(crate) fn boundary(&self) -> Result<Boundary, ()> {
        let path = self.0.lock().map_err(|_| ())?.path.clone();
        let root = path.map(|p| p.canonicalize()).transpose().map_err(|_| ())?;
        if root.as_ref().is_some_and(|p| !p.is_dir()) {
            return Err(());
        }
        Ok(Boundary(root))
    }
}

impl From<&Path> for Checkout {
    fn from(path: &Path) -> Self {
        let checkout = Self::default();
        checkout.update(Some(path));
        checkout
    }
}

pub(crate) struct Boundary(Option<PathBuf>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Storage,
    Cli,
}

impl Boundary {
    pub(crate) fn contains(&self, path: &Path) -> bool {
        self.0.as_ref().is_some_and(|root| path.starts_with(root))
    }

    // A final canonical path alone loses intermediate symlinks. Walk each
    // link, including relative targets, checking for Git directories or
    // worktree pointer files without reading any repository configuration.
    pub(crate) fn outside(&self, path: &Path) -> Result<(), ()> {
        self.check(path, Scope::Storage)
    }

    // An installed CLI may live in the package directories of a package
    // manager's own repository.
    // The open checkout and every other repository stay excluded.
    pub(crate) fn outside_for_cli(&self, path: &Path) -> Result<(), ()> {
        self.check(path, Scope::Cli)
    }

    fn check(&self, path: &Path, scope: Scope) -> Result<(), ()> {
        let mut current = PathBuf::new();
        self.walk(&mut current, path, &mut 40, scope)?;
        if current != path.canonicalize().map_err(|_| ())?
            || (scope == Scope::Cli && crate::platform::package_repository(&current))
        {
            return Err(());
        }
        Ok(())
    }

    fn walk(
        &self,
        current: &mut PathBuf,
        path: &Path,
        links: &mut u8,
        scope: Scope,
    ) -> Result<(), ()> {
        for part in path.components() {
            match part {
                // A bare "C:" refers to the drive's current directory. Wait for
                // the root separator before probing it.
                Component::Prefix(prefix) => {
                    use std::path::Prefix;
                    if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) {
                        return Err(());
                    }
                    current.push(part);
                    continue;
                }
                Component::ParentDir => {
                    current.pop();
                    continue;
                }
                Component::CurDir => continue,
                _ => current.push(part),
            }
            crate::platform::normalize_component(current).map_err(|_| ())?;
            if self.contains(current)
                || (scope == Scope::Cli && crate::platform::outside_packages(current))
            {
                return Err(());
            }
            let meta = current.symlink_metadata().map_err(|_| ())?;
            if meta.is_symlink() {
                *links = links.checked_sub(1).ok_or(())?;
                let target = current.read_link().map_err(|_| ())?;
                current.pop();
                self.walk(current, &target, links, scope)?;
            } else if meta.is_dir() {
                let git = current.join(".git");
                match git.symlink_metadata() {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    // Some sandboxes reserve an empty .git directory in
                    // writable mounts. It cannot describe a worktree.
                    Ok(m) if m.is_dir() && git.read_dir().map_err(|_| ())?.next().is_none() => {}
                    Ok(m)
                        if m.is_dir()
                            && scope == Scope::Cli
                            && crate::platform::package_repository(current) => {}
                    _ => return Err(()),
                }
            }
        }
        Ok(())
    }
}
