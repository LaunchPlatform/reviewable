use super::{
    Account, Error, Job, Persistence, Result, Session, Store, Transport, Update, auth,
    installations,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
struct Mock(RefCell<VecDeque<(&'static str, Value)>>);
impl Mock {
    fn reply(&self, path: &'static str, value: Value) {
        self.0.borrow_mut().push_back((path, value));
    }
    fn read<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let (expected, value) = self.0.borrow_mut().pop_front().expect("unexpected request");
        if expected != path {
            return Err(Error::Invalid);
        }
        serde_json::from_value(value).map_err(|_| Error::Invalid)
    }
}
impl Transport for Mock {
    fn post<T: DeserializeOwned>(&self, path: &str, fields: &[(&str, &str)]) -> Result<T> {
        if !fields.contains(&("client_id", super::CLIENT_ID)) {
            return Err(Error::Invalid);
        }
        if fields.iter().any(|(key, _)| *key == "client_secret") {
            return Err(Error::Invalid);
        }
        self.read(path)
    }
    fn get<T: DeserializeOwned>(&self, path: &str, token: &str) -> Result<T> {
        if token != "access" {
            return Err(Error::Invalid);
        }
        self.read(path)
    }
}

#[derive(Default)]
struct Memory(RefCell<Option<Value>>);
impl Store for Memory {
    fn load(&self) -> Result<Option<Session>> {
        Ok(self
            .0
            .borrow()
            .as_ref()
            .map(|v| serde_json::from_value(v.clone()).unwrap()))
    }
    fn save(&self, session: &Session) -> Result<()> {
        self.0.replace(Some(serde_json::to_value(session).unwrap()));
        Ok(())
    }
    fn clear(&self) -> Result<()> {
        self.0.replace(None);
        Ok(())
    }
}

fn device(api: &Mock) {
    api.reply(
        "device/code",
        json!({"device_code":"private","user_code":"DISPLAY","expires_in":900,"interval":5}),
    );
}

fn exchange(api: &Mock) {
    api.reply(
        "oauth/access_token",
        json!({"access_token":"access","refresh_token":"rotated","expires_in":28800}),
    );
}

#[test]
fn respects_pending_and_slow_down() {
    let api = Mock::default();
    device(&api);
    for error in ["authorization_pending", "slow_down"] {
        api.reply("oauth/access_token", json!({"error":error}));
    }
    exchange(&api);
    let mut waits = Vec::new();
    let tokens = auth::poll_device(
        &api,
        &AtomicBool::default(),
        |code| assert_eq!(code, "DISPLAY"),
        |delay| {
            waits.push(delay.as_secs());
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(waits, [5, 5, 10]);
    assert_eq!(tokens.access, "access");
}

#[test]
fn denied_expired_and_cancelled() {
    let api = Mock::default();
    let cancel = AtomicBool::default();
    for (error, expected) in [
        ("access_denied", Error::Denied),
        ("expired_token", Error::CodeExpired),
    ] {
        device(&api);
        api.reply("oauth/access_token", json!({"error":error}));
        assert_eq!(
            auth::poll_device(&api, &cancel, |_| (), |_| Ok(())).err(),
            Some(expected)
        );
    }
    device(&api);
    assert_eq!(
        auth::authorize(&api, &cancel, |_| cancel.store(true, Ordering::Relaxed)).err(),
        Some(Error::Cancelled)
    );
}

fn saved() -> Memory {
    Memory(RefCell::new(Some(
        json!({"tokens":{"access":"old","refresh":"previous","expires":0},"user":{"id":42,"login":"old"}}),
    )))
}

#[test]
fn restore_rotates_and_checks_identity_then_disconnects() {
    let api = Mock::default();
    let store = saved();
    let mut account = Account::default();
    exchange(&api);
    api.reply(
        "/user",
        json!({"id":42,"login":"new","avatar_url":"https://avatars.githubusercontent.com/u/42"}),
    );
    api.reply(
        "/user/installations?per_page=100&page=1",
        json!({"installations":[]}),
    );
    let cancel = AtomicBool::default();
    let updates = RefCell::new(Vec::new());
    account
        .execute(
            Job::Restore,
            &cancel,
            |u| updates.borrow_mut().push(u),
            &api,
            &store,
        )
        .unwrap();
    assert!(
        matches!(&updates.borrow()[..],[Update::Profile(login,Some(url),Persistence::Saved,_),Update::Access(access, _)] if url.ends_with("/42") && login=="new" && access.is_empty())
    );
    assert_eq!(
        store.0.borrow().as_ref().unwrap()["tokens"]["refresh"],
        "rotated"
    );
    account
        .execute(Job::Disconnect, &cancel, |_| (), &api, &store)
        .unwrap();
    assert!(store.load().unwrap().is_none() && account.session.is_none());
}

#[test]
fn revoked_refresh_requires_sign_in() {
    let api = Mock::default();
    api.reply("oauth/access_token", json!({"error":"bad_refresh_token"}));
    assert_eq!(
        Account::default().execute(
            Job::Restore,
            &AtomicBool::default(),
            |_| panic!(),
            &api,
            &saved()
        ),
        Err(Error::Expired)
    );
}

#[test]
fn lists_selected_repositories_across_pages() {
    let api = Mock::default();
    api.reply("/user/installations?per_page=100&page=1",json!({"installations":[{"id":9,"account":{"login":"org","avatar_url":"https://avatars.githubusercontent.com/u/9?v=4"}},{"id":10,"account":{"login":"suspended"},"suspended_at":"today"}]}));
    let repos: Vec<_> = (0..100)
        .map(|i| json!({"full_name":format!("org/{i}")}))
        .collect();
    api.reply(
        "/user/installations/9/repositories?per_page=100&page=1",
        json!({"repositories":repos}),
    );
    api.reply(
        "/user/installations/9/repositories?per_page=100&page=2",
        json!({"repositories":[{"full_name":"org/private"}]}),
    );
    let access = installations::list(&api, "access", &AtomicBool::default()).unwrap();
    assert_eq!(access.len(), 1);
    assert_eq!(
        access[0].avatar_url.as_deref(),
        Some("https://avatars.githubusercontent.com/u/9?v=4")
    );
    assert_eq!(access[0].repos.len(), 101);
    assert_eq!(access[0].repos.last().unwrap(), "org/private");
}

#[test]
fn first_sign_in_commits_only_after_the_ui_accepts_the_identity() {
    let api = Mock::default();
    let store = Memory::default();
    let mut account = Account::default();
    let cancel = AtomicBool::default();
    api.reply(
        "device/code",
        json!({"device_code":"private","user_code":"DISPLAY","expires_in":60,"interval":1}),
    );
    exchange(&api);
    api.reply("/user", json!({"id":42,"login":"octocat"}));
    let updates = RefCell::new(Vec::new());
    account
        .execute(
            Job::SignIn,
            &cancel,
            |u| updates.borrow_mut().push(u),
            &api,
            &store,
        )
        .unwrap();
    assert!(store.load().unwrap().is_none());
    let mut updates = updates.into_inner().into_iter();
    assert!(matches!(updates.next(),Some(Update::Code(code)) if code=="DISPLAY"));
    let Some(Update::Authorized(session)) = updates.next() else {
        panic!("missing verified identity")
    };
    api.reply(
        "/user/installations?per_page=100&page=1",
        json!({"installations":[]}),
    );
    account
        .execute(Job::Commit(session), &cancel, |_| (), &api, &store)
        .unwrap();
    assert_eq!(store.load().unwrap().unwrap().user.id, 42);
}

#[test]
fn unavailable_keyring_keeps_the_connection_in_memory() {
    let api = Mock::default();
    let store = Memory::default();
    let mut account = Account {
        persistence: Persistence::Unavailable,
        ..Account::default()
    };
    let session = saved().load().unwrap().unwrap();
    exchange(&api);
    api.reply(
        "/user/installations?per_page=100&page=1",
        json!({"installations":[]}),
    );
    account
        .execute(
            Job::Commit(session),
            &AtomicBool::default(),
            |_| (),
            &api,
            &store,
        )
        .unwrap();
    assert!(account.session.is_some());
    assert!(store.load().unwrap().is_none());
}

#[test]
fn disabled_device_flow_points_to_registration_settings() {
    let api = Mock::default();
    api.reply("device/code", json!({"error":"device_flow_disabled"}));
    assert_eq!(
        auth::authorize(&api, &AtomicBool::default(), |_| panic!("no code expected")).err(),
        Some(Error::Configuration)
    );
}

#[test]
fn disconnect_drops_temporary_session_even_when_keyring_is_locked() {
    struct Locked;
    impl Store for Locked {
        fn load(&self) -> Result<Option<Session>> {
            Err(Error::Storage)
        }
        fn save(&self, _: &Session) -> Result<()> {
            Err(Error::Storage)
        }
        fn clear(&self) -> Result<()> {
            Err(Error::Storage)
        }
    }
    let mut account = Account::default();
    account.save(&Locked, saved().load().unwrap().unwrap());
    let updates = RefCell::new(Vec::new());
    let result = account.execute(
        Job::Disconnect,
        &AtomicBool::default(),
        |event| updates.borrow_mut().push(event),
        &Mock::default(),
        &Locked,
    );
    assert!(result.is_err(), "warn about the unreachable keyring");
    assert!(
        account.session.is_none(),
        "local session survived disconnect"
    );
    assert!(matches!(updates.borrow().as_slice(), [Update::SignedOut]));
}
