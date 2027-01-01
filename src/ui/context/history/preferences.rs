//! Per-user model preferences. Chat history has a separate, long-lived lock.
//! Use a short write lock and compare with the window's last saved version
//! so closing an older window cannot undo another window's edits.
use super::super::models::Registry;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(super) struct Preferences {
    path: PathBuf,
    committed: Registry,
    bytes: Vec<u8>,
}

pub(super) fn lock(path: &Path) -> io::Result<fs::File> {
    let file = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    file.lock()?;
    Ok(file)
}

impl Preferences {
    pub(super) fn open(path: PathBuf, registry: &mut Registry) -> io::Result<Self> {
        // History holds the startup lock during migration.
        let bytes = match fs::read(&path) {
            Ok(data) => {
                let mut saved: Registry = serde_json::from_slice(&data)?;
                saved.validate()?;
                *registry = saved;
                data
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let bytes = serde_json::to_vec(registry)?;
                Self::replace(&path, &bytes)?;
                bytes
            }
            Err(e) => return Err(e),
        };
        // A picker change must not conflict with model edits in another window.
        let selection = path.with_file_name("ai-selection.json");
        registry.last_selected = match fs::read(selection) {
            Ok(data) => serde_json::from_slice(&data).ok(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        Ok(Self {
            path,
            committed: registry.clone(),
            bytes,
        })
    }
    fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write as _;
        let mut temp =
            tempfile::NamedTempFile::new_in(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        temp.write_all(bytes)?;
        temp.persist(path)?;
        Ok(())
    }
    pub(super) fn saved(&self) -> &Registry {
        &self.committed
    }

    pub(super) fn save(&mut self, registry: Registry) -> io::Result<()> {
        let bytes = serde_json::to_vec(&registry)?;
        if bytes == self.bytes && registry.last_selected == self.committed.last_selected {
            return Ok(());
        }
        if bytes != self.bytes {
            let _lock = lock(&self.path)?;
            if fs::read(&self.path)? != self.bytes {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            Self::replace(&self.path, &bytes)?;
        }
        self.bytes = bytes;
        if registry.last_selected != self.committed.last_selected
            && let Some(last) = &registry.last_selected
        {
            Self::replace(
                &self.path.with_file_name("ai-selection.json"),
                &serde_json::to_vec(last)?,
            )?;
        }
        // Remove retired keyring entries only after their replacements are durable.
        for prior in &self.committed.items {
            if let Some(id) = &prior.credential
                && !registry
                    .items
                    .iter()
                    .any(|m| m.credential.as_ref() == Some(id))
            {
                let _ = prior.delete_key();
            }
        }
        self.committed = registry;
        Ok(())
    }
}
