//! GitHub.com account for this desktop profile.
mod auth;
pub(crate) mod avatar;
mod client;
mod credentials;
mod installations;

use auth::Tokens;
use client::Transport;
pub(crate) use client::{MergeMethod, MergeRules, Operation, Repositories};
use credentials::Store;
pub(crate) use installations::Access;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub(crate) const API_ORIGIN: &str = "https://api.github.com";

const CLIENT_ID: &str = match option_env!("REVIEWABLE_GITHUB_CLIENT_ID") {
    Some(id) => id,
    None => "Iv23lij7TgUth01kCtr0",
};
pub(crate) const SLUG: &str = match option_env!("REVIEWABLE_GITHUB_APP_SLUG") {
    Some(slug) => slug,
    None => "reviewable-desktop",
};

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Error {
    #[error("{0}")]
    Api(String),
    #[error("Merge status unknown. Check GitHub before retrying.")]
    MergeUnknown,
    #[error(
        "You have a pending review. Choose Add to review or submit it from the Review tab before posting directly."
    )]
    PendingReview,
    #[error("Could not reach GitHub. Check your connection and retry.")]
    Network,
    #[error("Unexpected GitHub response. Check that expiring tokens are enabled.")]
    Invalid,
    #[error("GitHub limited this request. Check organization access and SSO, or retry later.")]
    Restricted,
    #[error("GitHub authorization expired or was revoked. Sign in again.")]
    Expired,
    #[error("This code expired. Start again for a new code.")]
    CodeExpired,
    #[error("GitHub authorization was declined.")]
    Denied,
    #[error("Check the GitHub App client ID and enable Device Flow.")]
    Configuration,
    #[error("Cannot access saved credentials. Unlock your keyring and retry.")]
    Storage,
    #[error(
        "Signed out for this session. Saved credentials may remain. Unlock your keyring and retry removal."
    )]
    Removal,
    #[error("Cancelled")]
    Cancelled,
}

fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct User {
    pub id: u64,
    pub login: String,
    #[serde(skip_serializing)]
    pub avatar_url: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Session {
    user: User,
    tokens: Tokens,
}

pub(crate) enum Job {
    Restore,
    SignIn,
    Commit(Session),
    Refresh,
    Disconnect,
}

pub(crate) enum Update {
    Code(String),
    Authorized(Session),
    Profile(String, Option<String>, Persistence, Duration),
    Access(Vec<Access>, std::sync::Arc<Repositories>),
    SignedOut,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Persistence {
    #[default]
    Saved,
    Temporary,
    Unavailable,
}

#[derive(Default)]
pub(crate) struct Account {
    session: Option<Session>,
    persistence: Persistence,
}

impl Account {
    pub(crate) fn run(
        &mut self,
        job: Job,
        cancel: &AtomicBool,
        send: impl Fn(Update),
    ) -> Result<()> {
        use crate::diagnostics::{
            Level::{Debug, Info, Warn},
            event, scope,
        };
        let _scope = scope("auth", "job");
        event(
            Info,
            "auth",
            match &job {
                Job::Restore => "restore",
                Job::SignIn => "sign_in",
                Job::Commit(_) => "authorized",
                Job::Refresh => "refresh",
                Job::Disconnect => "disconnect",
            },
        );
        self.execute(
            job,
            cancel,
            send,
            &client::Client::new(),
            &credentials::Keychain,
        )
        .inspect(|()| event(Debug, "auth", "complete"))
        .inspect_err(|err| match err {
            Error::Cancelled => event(Debug, "auth", "cancelled"),
            Error::Expired => event(Warn, "auth", "expired"),
            _ => event(crate::diagnostics::Level::Error, "auth", "failed"),
        })
    }

    fn save(&mut self, store: &impl Store, session: Session) {
        if self.persistence != Persistence::Unavailable {
            self.persistence = if store.save(&session).is_ok() {
                Persistence::Saved
            } else {
                Persistence::Temporary
            };
        }
        self.session = Some(session);
    }

    fn execute(
        &mut self,
        job: Job,
        cancel: &AtomicBool,
        send: impl Fn(Update),
        api: &impl Transport,
        store: &impl Store,
    ) -> Result<()> {
        check(cancel)?;
        let committed = matches!(job, Job::Commit(_));
        match job {
            Job::Disconnect => {
                self.session = None;
                send(Update::SignedOut);
                if self.persistence != Persistence::Unavailable {
                    store.clear().map_err(|_| Error::Removal)?;
                }
                return Ok(());
            }
            Job::Restore => {
                self.session = store
                    .load()
                    .inspect_err(|_| self.persistence = Persistence::Unavailable)?;
                self.persistence = Persistence::Saved;
                if self.session.is_none() {
                    send(Update::SignedOut);
                    return Ok(());
                }
            }
            Job::SignIn => {
                let tokens = auth::authorize(api, cancel, |code| send(Update::Code(code)))?;
                check(cancel)?;
                let user = api.get("/user", &tokens.access)?;
                check(cancel)?;
                // Only commit if the UI still accepts this generation.
                send(Update::Authorized(Session { user, tokens }));
                return Ok(());
            }
            Job::Commit(session) => self.save(store, session),
            Job::Refresh => {}
        }
        check(cancel)?;
        let Some(session) = self.session.as_mut() else {
            return Err(Error::Expired);
        };
        if session.tokens.refresh_in().is_zero() {
            session.tokens = session.tokens.refresh(api)?;
            if self.persistence != Persistence::Unavailable && store.save(session).is_err() {
                self.persistence = Persistence::Temporary;
            }
        }
        let token = &session.tokens.access;
        if !committed {
            let user: User = api.get("/user", token)?;
            if user.id != session.user.id {
                return Err(Error::Expired);
            }
            session.user = user;
        }
        send(Update::Profile(
            session.user.login.clone(),
            session.user.avatar_url.clone(),
            self.persistence,
            session.tokens.refresh_in(),
        ));
        let access = installations::list(api, token, cancel)?;
        let repos = Repositories::new(session.user.id, token, &access);
        send(Update::Access(access, std::sync::Arc::new(repos)));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
