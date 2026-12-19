//! Keep the rotating pair in a single OS credential, separate for each registration.
use super::{CLIENT_ID, Error, Result, Session};
use keyring::Entry;

pub(super) trait Store {
    fn load(&self) -> Result<Option<Session>>;
    fn save(&self, session: &Session) -> Result<()>;
    fn clear(&self) -> Result<()>;
}

pub(super) struct Keychain;

fn entry() -> Result<Entry> {
    Entry::new("com.launchplatform.reviewable.github", CLIENT_ID).map_err(|_| Error::Storage)
}

impl Store for Keychain {
    fn load(&self) -> Result<Option<Session>> {
        match entry()?.get_password() {
            Ok(json) => serde_json::from_str(&json)
                .map(Some)
                .map_err(|_| Error::Storage),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(Error::Storage),
        }
    }
    fn save(&self, session: &Session) -> Result<()> {
        let json = serde_json::to_string(session).map_err(|_| Error::Storage)?;
        entry()?.set_password(&json).map_err(|_| Error::Storage)
    }
    fn clear(&self) -> Result<()> {
        match entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(Error::Storage),
        }
    }
}
