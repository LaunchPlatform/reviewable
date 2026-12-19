//! Access and refresh tokens. The live store is the OS keychain.

#[cfg(test)]
use std::sync::Mutex;

use serde::Deserialize;
use serde::Serialize;

use super::oauth::GitHubError;

const SERVICE: &str = "reviewable";
const ACCOUNT: &str = "github-user";

/// Tokens for the signed-in GitHub user. Debug redacts the secrets.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredSession {
    pub(crate) access_token: String,
    pub(crate) refresh_token: Option<String>,
    /// Unix seconds when `access_token` expires. `None` means it does not expire.
    pub(crate) expires_at: Option<u64>,
    pub(crate) login: String,
    pub(crate) user_id: u64,
}

impl std::fmt::Debug for StoredSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredSession")
            .field("access_token", &"<redacted>")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field("expires_at", &self.expires_at)
            .field("login", &self.login)
            .field("user_id", &self.user_id)
            .finish()
    }
}

/// Load, save, and clear the GitHub session.
pub(crate) trait TokenStore: Send + Sync {
    /// # Errors
    ///
    /// Returns an error when the store cannot be read.
    fn load(&self) -> Result<Option<StoredSession>, GitHubError>;
    /// # Errors
    ///
    /// Returns an error when the store cannot be written.
    fn save(&self, session: &StoredSession) -> Result<(), GitHubError>;
    /// # Errors
    ///
    /// Returns an error when the store cannot be cleared.
    fn clear(&self) -> Result<(), GitHubError>;
}

/// Process-local store for tests.
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct MemoryStore {
    session: Mutex<Option<StoredSession>>,
}

#[cfg(test)]
impl TokenStore for MemoryStore {
    fn load(&self) -> Result<Option<StoredSession>, GitHubError> {
        Ok(self
            .session
            .lock()
            .expect("memory token store lock poisoned")
            .clone())
    }

    fn save(&self, session: &StoredSession) -> Result<(), GitHubError> {
        *self
            .session
            .lock()
            .expect("memory token store lock poisoned") = Some(session.clone());
        Ok(())
    }

    fn clear(&self) -> Result<(), GitHubError> {
        *self
            .session
            .lock()
            .expect("memory token store lock poisoned") = None;
        Ok(())
    }
}

/// OS keychain store used by the desktop app.
#[derive(Debug, Default)]
pub(crate) struct KeychainStore;

impl TokenStore for KeychainStore {
    fn load(&self) -> Result<Option<StoredSession>, GitHubError> {
        let entry = keyring_entry()?;
        match entry.get_password() {
            Ok(text) => {
                let session = serde_json::from_str(&text).map_err(|err| {
                    GitHubError::Message(format!("stored GitHub session is unreadable: {err}"))
                })?;
                Ok(Some(session))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(GitHubError::Message(format!("keychain read failed: {err}"))),
        }
    }

    fn save(&self, session: &StoredSession) -> Result<(), GitHubError> {
        let text = serde_json::to_string(session).map_err(|err| {
            GitHubError::Message(format!("could not encode GitHub session: {err}"))
        })?;
        keyring_entry()?
            .set_password(&text)
            .map_err(|err| GitHubError::Message(format!("keychain write failed: {err}")))
    }

    fn clear(&self) -> Result<(), GitHubError> {
        match keyring_entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(GitHubError::Message(format!(
                "keychain delete failed: {err}"
            ))),
        }
    }
}

/// Keychain store for the running app.
pub(crate) fn keychain_store() -> KeychainStore {
    KeychainStore
}

fn keyring_entry() -> Result<keyring::Entry, GitHubError> {
    keyring::Entry::new(SERVICE, ACCOUNT)
        .map_err(|err| GitHubError::Message(format!("keychain is unavailable: {err}")))
}
