//! Only an opaque login reference accompanies executable approval. Each
//! login gets a new ID so late token refreshes cannot resurrect a signed-out
//! account or overwrite another window's replacement login.
use super::{
    AtomicBool, Checkout, CliProvider, Installation, Ordering, Path, PathBuf, Record, Result,
    directory, load, location, lock, select, write,
};
use crate::codex::trace::{event, startup};
use crate::connection::Connection;
use serde::{Deserialize, Serialize};
use std::fs;
use std::time::Instant;

#[cfg(windows)]
mod dpapi;

#[cfg(windows)]
const UNAVAILABLE: &str =
    "Could not access saved Codex sign-in. Check your Windows profile and try again.";
#[cfg(not(windows))]
const UNAVAILABLE: &str =
    "Could not access saved Codex sign-in. Unlock your keyring and try again.";
const CHANGED: &str = "Saved Codex installation changed. Check the CLI again.";

#[derive(Serialize, Deserialize)]
struct Secret {
    installation: Record,
    account: String,
    auth: String,
}

trait Vault: Send {
    fn prefix(&self) -> &'static str {
        ""
    }
    fn new_id(&self) -> String {
        format!("{}{}", self.prefix(), uuid::Uuid::new_v4())
    }

    // A backend change retains the UUID so a pending retry or sign-out
    // still identifies the same login, even after a failed catalog check.
    fn write_id(&self, id: &str) -> String {
        if id.starts_with(self.prefix()) {
            id.to_owned()
        } else {
            format!("{}legacy:{id}", self.prefix())
        }
    }
    fn matches(&self, saved: &str, expected: &str) -> bool {
        saved == expected || saved == self.write_id(expected)
    }

    // Publication can outlive an interrupted migration. Retry legacy cleanup
    // on explicit removal, never when rolling back an unpublished file.
    fn revoke(&self, id: &str) -> Result<()> {
        if !self.prefix().is_empty()
            && let Some(old) = id
                .strip_prefix(self.prefix())
                .and_then(|s| s.strip_prefix("legacy:"))
        {
            uuid::Uuid::parse_str(old).map_err(|_| UNAVAILABLE)?;
            self.remove(old)?;
        }
        self.remove(id)
    }

    fn read(&self, id: &str) -> Result<String>;
    fn put(&self, id: &str, value: &str) -> Result<()>;
    fn remove(&self, id: &str) -> Result<()>;
}

#[cfg(windows)]
fn vault(dir: &Path, root: &Checkout) -> Box<dyn Vault> {
    Box::new(dpapi::Store::new(dir, root))
}

#[cfg(not(windows))]
fn vault(_: &Path, _: &Checkout) -> Box<dyn Vault> {
    Box::new(Keyring)
}

struct Keyring;
fn entry(id: &str) -> Result<keyring::Entry> {
    let id = uuid::Uuid::parse_str(id).map_err(|_| UNAVAILABLE)?;
    keyring::Entry::new("com.launchplatform.reviewable.codex", &id.to_string())
        .map_err(|_| UNAVAILABLE)
}
impl Vault for Keyring {
    fn read(&self, id: &str) -> Result<String> {
        entry(id)?.get_password().map_err(|_| UNAVAILABLE)
    }
    fn put(&self, id: &str, value: &str) -> Result<()> {
        entry(id)?.set_password(value).map_err(|_| UNAVAILABLE)
    }
    fn remove(&self, id: &str) -> Result<()> {
        match entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(UNAVAILABLE),
        }
    }
}

pub(super) fn delete(dir: &Path, root: &Checkout, provider: CliProvider) -> Result<()> {
    if provider == CliProvider::Codex
        && let Some(id) = load(dir, root, provider).and_then(|r| r.login)
    {
        vault(dir, root).revoke(&id)?;
    }
    Ok(())
}

/// Opaque reference to one particular login, including when restoration
/// failed. A stale window must never remove a newer window's credentials.
#[derive(Clone)]
pub struct SavedLogin(String);

impl std::fmt::Debug for SavedLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SavedLogin").finish_non_exhaustive()
    }
}

impl SavedLogin {
    /// Look up only the approval reference. Call on a worker at window startup.
    #[must_use]
    pub fn find(root: &Checkout) -> Option<Self> {
        let record = directory()
            .ok()
            .and_then(|dir| load(&dir, root, CliProvider::Codex));
        event(match &record {
            None => "login approval_unavailable",
            Some(record) if record.login.is_some() => "login reference_found",
            Some(_) => "login no_reference",
        });
        record?.login.map(Self)
    }

    /// Remove this login, retaining executable approval and model choices.
    ///
    /// # Errors
    /// Reports unsafe storage or inaccessible credentials.
    pub fn sign_out(&self, root: &Checkout) -> Result<()> {
        let dir = directory()?;
        clear(&dir, root, vault(&dir, root).as_ref(), &self.0)
    }

    /// Reconnect without searching PATH or opening a browser.
    ///
    /// # Errors
    /// Rejects changed installations, inaccessible credentials and failed account checks.
    pub fn resume(&self, root: &Checkout, cancel: &AtomicBool) -> Result<Connection> {
        event("login resume_started");
        let dir = directory()?;
        let vault = vault(&dir, root);
        restore(dir, root, cancel, vault, &self.0)
    }
}
fn clear(dir: &Path, root: &Checkout, vault: &dyn Vault, expected: &str) -> Result<()> {
    location(dir, root, CliProvider::Codex)?;
    if !dir.exists() {
        return Ok(());
    }
    let _guard = lock(dir)?;
    location(dir, root, CliProvider::Codex)?;
    if let Some(mut record) = load(dir, root, CliProvider::Codex)
        && let Some(id) = record.login.as_deref()
        && vault.matches(id, expected)
    {
        vault.revoke(id)?;
        record.login = None;
        write(&location(dir, root, CliProvider::Codex)?, &record)?;
    }
    Ok(())
}

fn restore(
    dir: PathBuf,
    root: &Checkout,
    cancel: &AtomicBool,
    vault: Box<dyn Vault>,
    id: &str,
) -> Result<Connection> {
    let start = Instant::now();
    let record = load(&dir, root, CliProvider::Codex);
    startup("approval", start.elapsed());
    let record = record.ok_or_else(|| {
        event("login approval_unavailable");
        CHANGED
    })?;
    let Some(id) = record
        .login
        .as_deref()
        .filter(|saved| vault.matches(saved, id))
    else {
        event("login reference_changed");
        return Err(CHANGED);
    };
    let start = Instant::now();
    let discovery = select(CliProvider::Codex, None, root, cancel, Some(&record));
    startup("inspect", start.elapsed());
    let cli = discovery
        .candidate
        .inspect_err(|_| event("login executable_unavailable"))?;
    if !cli.approved() {
        event("login executable_unapproved");
        return Err(CHANGED);
    }
    let start = Instant::now();
    let value = vault.read(id);
    startup("credential_read", start.elapsed());
    let value = value.inspect_err(|_| event("login storage_read_failed"))?;
    let secret: Secret = serde_json::from_str(&value).map_err(|_| {
        event("login invalid_record");
        UNAVAILABLE
    })?;
    if secret.installation != record || secret.auth.is_empty() {
        event("login invalid_record");
        return Err(CHANGED);
    }
    let process = cli
        .launch_with_auth(root, cancel, Some(&secret.auth))
        .inspect_err(|_| event("login launch_failed"))?;
    let login = Login {
        dir,
        root: root.clone(),
        record,
        vault,
        previous: Some(secret),
    };
    Connection::start(process, cancel, Some(login), |_| Err(UNAVAILABLE))
        .inspect_err(|_| event("login resume_failed"))
}

pub(crate) struct Login {
    dir: PathBuf,
    root: Checkout,
    record: Record,
    vault: Box<dyn Vault>,
    previous: Option<Secret>,
}
impl Login {
    pub(crate) fn new(cli: &Installation, root: &Checkout) -> Option<Self> {
        let dir = directory().ok()?;
        let record = load(&dir, root, CliProvider::Codex)?;
        (cli.provider == CliProvider::Codex && record.matches(cli)).then(|| Self {
            vault: vault(&dir, root),
            dir,
            root: root.clone(),
            record,
            previous: None,
        })
    }

    pub(crate) fn reference(&self) -> Option<SavedLogin> {
        self.record.login.clone().map(SavedLogin)
    }

    pub(crate) fn account(&self) -> Option<&str> {
        self.previous.as_ref().map(|s| s.account.as_str())
    }

    pub(crate) fn sync(&mut self, home: &Path, account: &str, cancel: &AtomicBool) -> Result<()> {
        location(&self.dir, &self.root, CliProvider::Codex)?;
        let _guard = lock(&self.dir)?;
        if load(&self.dir, &self.root, CliProvider::Codex).as_ref() != Some(&self.record)
            || cancel.load(Ordering::Relaxed)
        {
            return Err(CHANGED);
        }
        let file = home.join("auth.json");
        let meta = file.symlink_metadata().map_err(|_| UNAVAILABLE)?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > 65536 {
            return Err(UNAVAILABLE);
        }
        let auth = fs::read_to_string(file).map_err(|_| UNAVAILABLE)?;
        let id = if let Some(previous) = &self.previous {
            let old = self.record.login.as_deref().ok_or(UNAVAILABLE)?;
            let id = self.vault.write_id(old);
            if previous.auth == auth && id == old {
                return Ok(());
            }
            let saved: Secret =
                serde_json::from_str(&self.vault.read(old)?).map_err(|_| UNAVAILABLE)?;
            if saved.auth != previous.auth
                || saved.installation != self.record
                || saved.account != previous.account
            {
                return Err(CHANGED);
            }
            location(&self.dir, &self.root, CliProvider::Codex)?;
            id
        } else {
            self.vault.new_id()
        };
        let mut installation = self.record.clone();
        let old = installation.login.replace(id.clone());
        let secret = Secret {
            installation,
            account: account.into(),
            auth,
        };
        self.vault
            .put(
                &id,
                &serde_json::to_string(&secret).map_err(|_| UNAVAILABLE)?,
            )
            .inspect_err(|_| {
                event(if self.previous.is_some() {
                    "login storage_update_failed"
                } else {
                    "login storage_write_failed"
                });
            })?;
        if old.as_deref() == Some(&id) {
            self.previous = Some(secret);
            return Ok(());
        }
        // Recheck after the potentially interactive vault operation. Never
        // publish a credential reference into a newly excluded directory.
        if cancel.load(Ordering::Relaxed)
            || location(&self.dir, &self.root, CliProvider::Codex)
                .and_then(|path| write(&path, &secret.installation))
                .is_err()
        {
            let _ = self.vault.remove(&id);
            return Err(UNAVAILABLE);
        }
        if let Some(old) = old {
            let _ = self.vault.revoke(&old);
        }
        self.record.clone_from(&secret.installation);
        self.previous = Some(secret);
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests;
