//! Windows Credential Manager cannot hold large Codex logins. Only legacy
//! UUID references read it. A missing DPAPI file must never revive an old login.
use super::{
    Checkout, CliProvider, Keyring, Path, PathBuf, Result, UNAVAILABLE, Vault, fs, location,
};
use std::io::{ErrorKind, Read, Write};
use std::os::windows::fs::MetadataExt;
use windows_dpapi::{Scope, decrypt_data, encrypt_data};

const PREFIX: &str = "dpapi-v1:";
const REPARSE_POINT: u32 = 0x400;
// Allow for JSON escaping of the 64 KiB auth file, installation and DPAPI overhead.
const MAX_SIZE: u64 = 1024 * 1024;

pub(super) struct Store {
    dir: PathBuf,
    root: Checkout,
}

impl Store {
    pub(super) fn new(dir: &Path, root: &Checkout) -> Self {
        Self {
            dir: dir.into(),
            root: root.clone(),
        }
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        let uuid = uuid::Uuid::parse_str(id.strip_prefix(PREFIX).ok_or(UNAVAILABLE)?)
            .map_err(|_| UNAVAILABLE)?;
        location(&self.dir, &self.root, CliProvider::Codex)?;
        Ok(self.dir.join(format!("codex-{uuid}.dpapi")))
    }
}

impl Vault for Store {
    fn write_id(&self, id: &str) -> String {
        if id.starts_with(PREFIX) {
            id.to_owned()
        } else {
            format!("{PREFIX}{id}")
        }
    }

    fn read(&self, id: &str) -> Result<String> {
        if !id.starts_with(PREFIX) {
            return Keyring.read(id);
        }
        let path = self.path(id)?;
        let meta = path.symlink_metadata().map_err(|_| UNAVAILABLE)?;
        if !meta.is_file() || meta.file_attributes() & REPARSE_POINT != 0 || meta.len() > MAX_SIZE {
            return Err(UNAVAILABLE);
        }
        let file = crate::platform::open_approval(&path, &meta).ok_or(UNAVAILABLE)?;
        let mut data = Vec::new();
        file.take(MAX_SIZE + 1)
            .read_to_end(&mut data)
            .map_err(|_| UNAVAILABLE)?;
        if data.is_empty() || u64::try_from(data.len()).map_err(|_| UNAVAILABLE)? > MAX_SIZE {
            return Err(UNAVAILABLE);
        }
        let bytes =
            decrypt_data(&data, Scope::User, Some(id.as_bytes())).map_err(|_| UNAVAILABLE)?;
        String::from_utf8(bytes).map_err(|_| UNAVAILABLE)
    }

    fn put(&self, id: &str, value: &str) -> Result<()> {
        let data = encrypt_data(value.as_bytes(), Scope::User, Some(id.as_bytes()))
            .map_err(|_| UNAVAILABLE)?;
        if u64::try_from(data.len()).map_err(|_| UNAVAILABLE)? > MAX_SIZE {
            return Err(UNAVAILABLE);
        }
        let path = self.path(id)?;
        let mut temp = tempfile::NamedTempFile::new_in(&self.dir).map_err(|_| UNAVAILABLE)?;
        temp.write_all(&data).map_err(|_| UNAVAILABLE)?;
        temp.persist(path).map_err(|_| UNAVAILABLE)?;
        Ok(())
    }

    fn remove(&self, id: &str) -> Result<()> {
        if !id.starts_with(PREFIX) {
            return Keyring.remove(id);
        }
        match fs::remove_file(self.path(id)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(_) => Err(UNAVAILABLE),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_login_survives_reopen_and_rotation_without_plaintext() {
        let dir = tempfile::tempdir().unwrap();
        let root = Checkout::default();
        let store = Store::new(dir.path(), &root);
        let legacy = uuid::Uuid::new_v4().to_string();
        let id = store.write_id(&legacy);
        assert!(store.matches(&id, &legacy));
        let path = store.path(&id).unwrap();
        let value = "synthetic-codex-secret".repeat(1024);
        store.put(&id, &value).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(!bytes.windows(9).any(|w| w == b"synthetic"));
        let reopened = Store::new(dir.path(), &root);
        assert_eq!(reopened.read(&id).unwrap(), value);
        reopened.put(&id, "rotated").unwrap();
        assert_eq!(store.read(&id).unwrap(), "rotated");
        let other = store.write_id(&uuid::Uuid::new_v4().to_string());
        fs::write(store.path(&other).unwrap(), bytes).unwrap();
        assert!(store.read(&other).is_err());
        fs::write(&path, "corrupt").unwrap();
        assert!(store.read(&id).is_err());
        store.remove(&id).unwrap();
        assert!(!path.exists());
        store.remove(&id).unwrap();
        assert!(store.read(&id).is_err());
        assert!(store.path("dpapi-v1:../outside").is_err());
        root.update(Some(dir.path()));
        assert!(store.put(&id, &value).is_err());
        assert!(!path.exists());
    }
}
