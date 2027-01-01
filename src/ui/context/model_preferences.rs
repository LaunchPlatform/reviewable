//! Per-user model preferences. Chat history has a separate, long-lived lock.
//! Use a short write lock and compare with the window's last saved version
//! so closing an older window cannot undo another window's edits.
use super::models::ModelRegistry;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(super) struct ModelPreferencesStore {
    path: PathBuf,
    committed: ModelRegistry,
    bytes: Vec<u8>,
}

fn lock(path: &Path) -> io::Result<fs::File> {
    let file = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    file.lock()?;
    Ok(file)
}

impl ModelPreferencesStore {
    pub(super) fn open(history: &Path) -> io::Result<Self> {
        let path = history.with_file_name("model-registry.json");
        let _lock = lock(&path)?;
        let bytes = match fs::read(&path) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // Publish the reservation before another window can allocate an ID.
                // A crash or failed chat write can leave the old references on disk.
                let registry =
                    ModelRegistry::fresh(super::chat_store::last_saved_api_id(history)?)?;
                let bytes = serde_json::to_vec(&registry)?;
                Self::replace(&path, &bytes)?;
                bytes
            }
            Err(e) => return Err(e),
        };
        let mut committed: ModelRegistry = serde_json::from_slice(&bytes)?;
        committed.validate()?;
        // A picker change must not conflict with model edits in another window.
        let selection = path.with_file_name("last-model-selection.json");
        match fs::read(selection) {
            Ok(data) => committed.restore_selection(serde_json::from_slice(&data)?)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        Ok(Self {
            path,
            committed,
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
    pub(super) fn saved(&self) -> &ModelRegistry {
        &self.committed
    }

    pub(super) fn save(&mut self, registry: ModelRegistry) -> io::Result<()> {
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
                &self.path.with_file_name("last-model-selection.json"),
                &serde_json::to_vec(last)?,
            )?;
        }
        // Remove retired keyring entries only after their replacements are durable.
        for prior in &self.committed.api_models {
            if let Some(id) = &prior.credential_id
                && !registry
                    .api_models
                    .iter()
                    .any(|m| m.credential_id.as_ref() == Some(id))
            {
                let _ = prior.delete_key();
            }
        }
        self.committed = registry;
        Ok(())
    }
}
