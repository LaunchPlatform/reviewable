//! GitHub App user sign-in: PKCE, loopback redirect, refresh, and revoke.

use std::io::Read;
use std::io::Write;
use std::net::TcpListener;
use std::net::TcpStream;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use serde_json::Value;

use super::pkce::Pkce;
use super::store::StoredSession;
use super::store::TokenStore;

const AUTHORIZE_URL: &str = "https://github.com/login/oauth/authorize";
const TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
const USER_AGENT: &str = "reviewable";
const LOOPBACK_PATH: &str = "/oauth/callback";

/// GitHub App credentials. The secret is public in a desktop binary; PKCE is the protection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppConfig {
    pub(crate) client_id: String,
    pub(crate) client_secret: String,
    /// Override for tests. Production uses GitHub.
    pub(crate) authorize_url: String,
    pub(crate) token_url: String,
    pub(crate) api_base: String,
}

impl AppConfig {
    /// Reads `REVIEWABLE_GITHUB_CLIENT_ID` and `REVIEWABLE_GITHUB_CLIENT_SECRET`.
    pub(crate) fn from_env() -> Option<Self> {
        let client_id = std::env::var("REVIEWABLE_GITHUB_CLIENT_ID").ok()?;
        let client_secret = std::env::var("REVIEWABLE_GITHUB_CLIENT_SECRET").ok()?;
        if client_id.is_empty() || client_secret.is_empty() {
            return None;
        }
        Some(Self::github(client_id, client_secret))
    }

    /// Production GitHub endpoints.
    pub(crate) fn github(client_id: String, client_secret: String) -> Self {
        Self {
            client_id,
            client_secret,
            authorize_url: AUTHORIZE_URL.to_owned(),
            token_url: TOKEN_URL.to_owned(),
            api_base: "https://api.github.com".to_owned(),
        }
    }
}

/// Signed-in GitHub user, without tokens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SignedIn {
    pub(crate) login: String,
    pub(crate) user_id: u64,
}

/// Failure talking to GitHub or the local sign-in listener.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GitHubError {
    #[error("{0}")]
    Message(String),
    #[error("GitHub sign-in was cancelled")]
    Cancelled,
}

/// Opens the system browser, waits for the loopback callback, and stores tokens.
///
/// # Errors
///
/// Returns an error when the App is misconfigured, the user cancels, or GitHub rejects the exchange.
pub(crate) fn sign_in(
    config: &AppConfig,
    store: &dyn TokenStore,
    cancel: &AtomicBool,
    open_browser: impl FnOnce(&str) -> Result<(), GitHubError>,
) -> Result<SignedIn, GitHubError> {
    let pkce = Pkce::generate()?;
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|err| GitHubError::Message(format!("could not bind loopback: {err}")))?;
    listener
        .set_nonblocking(true)
        .map_err(|err| GitHubError::Message(format!("loopback listener: {err}")))?;
    let port = listener
        .local_addr()
        .map_err(|err| GitHubError::Message(format!("loopback address: {err}")))?
        .port();
    let redirect = format!("http://127.0.0.1:{port}{LOOPBACK_PATH}");
    let authorize = authorize_url(config, &redirect, &pkce);
    // Accept before the browser opens. A fast redirect can arrive immediately.
    let callback = std::thread::scope(|scope| {
        let handle = scope.spawn(|| wait_for_callback(&listener, cancel));
        if let Err(err) = open_browser(&authorize) {
            cancel.store(true, Ordering::Relaxed);
            let _ = handle.join();
            return Err(err);
        }
        handle.join().unwrap_or_else(|_| {
            Err(GitHubError::Message(
                "GitHub sign-in listener stopped".to_owned(),
            ))
        })
    })?;
    if callback.state != pkce.state {
        return Err(GitHubError::Message(
            "GitHub sign-in state did not match".to_owned(),
        ));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(GitHubError::Cancelled);
    }
    let tokens = exchange_code(config, &redirect, &callback.code, &pkce.verifier)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(GitHubError::Cancelled);
    }
    let user = fetch_user(config, &tokens.access_token)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(GitHubError::Cancelled);
    }
    let session = StoredSession {
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        expires_at: tokens.expires_at,
        login: user.login.clone(),
        user_id: user.user_id,
    };
    store.save(&session)?;
    Ok(user)
}

/// Loads the stored session, refreshing the access token when it is near expiry.
///
/// # Errors
///
/// Returns an error when no session is stored or refresh fails.
pub(crate) fn refresh_session(
    config: &AppConfig,
    store: &dyn TokenStore,
) -> Result<StoredSession, GitHubError> {
    let Some(mut session) = store.load()? else {
        return Err(GitHubError::Message(
            "Sign in to GitHub before using pull request comments.".to_owned(),
        ));
    };
    if needs_refresh(session.expires_at) {
        let Some(refresh) = session.refresh_token.clone() else {
            store.clear()?;
            return Err(GitHubError::Message(
                "GitHub session expired. Sign in again.".to_owned(),
            ));
        };
        let tokens = refresh_tokens(config, &refresh)?;
        session.access_token = tokens.access_token;
        session.refresh_token = tokens.refresh_token.or(session.refresh_token);
        session.expires_at = tokens.expires_at;
        store.save(&session)?;
    }
    Ok(session)
}

/// Revokes the user token when possible and clears the store.
///
/// # Errors
///
/// Returns an error when the store cannot be cleared.
pub(crate) fn sign_out(config: &AppConfig, store: &dyn TokenStore) -> Result<(), GitHubError> {
    if let Some(session) = store.load()? {
        revoke_token(config, &session.access_token);
    }
    store.clear()
}

/// One GitHub JSON page and the next `Link` URL, if any.
pub(super) struct ApiPage {
    pub(super) value: Value,
    pub(super) next: Option<String>,
}

/// HTTP helper used by comment calls.
pub(super) fn api_get(url: &str, token: &str) -> Result<Value, GitHubError> {
    Ok(api_get_page(url, token)?.value)
}

/// GET that keeps GitHub's pagination cursor.
pub(super) fn api_get_page(url: &str, token: &str) -> Result<ApiPage, GitHubError> {
    api_request("GET", url, token, None)
}

/// HTTP helper used by comment calls.
pub(super) fn api_post(url: &str, token: &str, body: &Value) -> Result<Value, GitHubError> {
    Ok(api_request("POST", url, token, Some(body))?.value)
}

fn authorize_url(config: &AppConfig, redirect: &str, pkce: &Pkce) -> String {
    format!(
        "{}?client_id={}&redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256&prompt=select_account",
        config.authorize_url,
        urlencoding_lite(&config.client_id),
        urlencoding_lite(redirect),
        urlencoding_lite(&pkce.state),
        urlencoding_lite(&pkce.challenge),
    )
}

struct Callback {
    code: String,
    state: String,
}

fn wait_for_callback(listener: &TcpListener, cancel: &AtomicBool) -> Result<Callback, GitHubError> {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(GitHubError::Cancelled);
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(callback) = read_callback(stream, cancel)? {
                    return Ok(callback);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(err) => {
                return Err(GitHubError::Message(format!(
                    "loopback accept failed: {err}"
                )));
            }
        }
    }
}

fn read_callback(
    mut stream: TcpStream,
    cancel: &AtomicBool,
) -> Result<Option<Callback>, GitHubError> {
    stream
        .set_nonblocking(false)
        .map_err(|err| GitHubError::Message(format!("loopback stream: {err}")))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .map_err(|err| GitHubError::Message(format!("loopback timeout: {err}")))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(GitHubError::Cancelled);
    }
    let mut buf = [0_u8; 4096];
    let n = match stream.read(&mut buf) {
        Ok(n) => n,
        Err(err)
            if err.kind() == std::io::ErrorKind::WouldBlock
                || err.kind() == std::io::ErrorKind::TimedOut =>
        {
            return Ok(None);
        }
        Err(err) => {
            return Err(GitHubError::Message(format!("loopback read failed: {err}")));
        }
    };
    let request = String::from_utf8_lossy(&buf[..n]);
    let target = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("");
    let path = target.split_once('?').map_or(target, |(path, _)| path);
    if path != LOOPBACK_PATH {
        let body = "Not the GitHub sign-in callback.";
        let response = format!(
            "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes());
        return Ok(None);
    }
    let query = target.split_once('?').map_or("", |(_, query)| query);
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        match key {
            "code" => code = Some(percent_decode(value)),
            "state" => state = Some(percent_decode(value)),
            "error" => error = Some(percent_decode(value)),
            _ => {}
        }
    }
    let body = if error.is_some() {
        "GitHub sign-in failed. You can close this window."
    } else {
        "Signed in to GitHub. You can close this window and return to Reviewable."
    };
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    if let Some(error) = error {
        return Err(GitHubError::Message(format!(
            "GitHub sign-in failed: {error}"
        )));
    }
    match (code, state) {
        (Some(code), Some(state)) if !code.is_empty() && !state.is_empty() => {
            Ok(Some(Callback { code, state }))
        }
        _ => Err(GitHubError::Message(
            "GitHub sign-in callback was missing a code".to_owned(),
        )),
    }
}

struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_at: Option<u64>,
}

fn exchange_code(
    config: &AppConfig,
    redirect: &str,
    code: &str,
    verifier: &str,
) -> Result<TokenResponse, GitHubError> {
    token_request(
        config,
        &[
            ("client_id", config.client_id.as_str()),
            ("client_secret", config.client_secret.as_str()),
            ("code", code),
            ("redirect_uri", redirect),
            ("code_verifier", verifier),
        ],
    )
}

fn refresh_tokens(config: &AppConfig, refresh_token: &str) -> Result<TokenResponse, GitHubError> {
    token_request(
        config,
        &[
            ("client_id", config.client_id.as_str()),
            ("client_secret", config.client_secret.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ],
    )
}

fn token_request(config: &AppConfig, form: &[(&str, &str)]) -> Result<TokenResponse, GitHubError> {
    let mut response = ureq::post(&config.token_url)
        .config()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .header("Accept", "application/json")
        .header("User-Agent", USER_AGENT)
        .send_form(form.iter().copied())
        .map_err(|err| GitHubError::Message(format!("GitHub token request failed: {err}")))?;
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|err| GitHubError::Message(format!("GitHub token body: {err}")))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|err| GitHubError::Message(format!("GitHub token JSON: {err}")))?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(GitHubError::Message(format!("GitHub token error: {error}")));
    }
    let access_token = value
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            GitHubError::Message("GitHub token response had no access_token".to_owned())
        })?
        .to_owned();
    let refresh_token = value
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let expires_at = value
        .get("expires_in")
        .and_then(Value::as_u64)
        .map(|secs| now_secs().saturating_add(secs));
    Ok(TokenResponse {
        access_token,
        refresh_token,
        expires_at,
    })
}

fn fetch_user(config: &AppConfig, token: &str) -> Result<SignedIn, GitHubError> {
    let value = api_get(
        &format!("{}/user", config.api_base.trim_end_matches('/')),
        token,
    )?;
    let login = value
        .get("login")
        .and_then(Value::as_str)
        .ok_or_else(|| GitHubError::Message("GitHub user response had no login".to_owned()))?
        .to_owned();
    let user_id = value
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| GitHubError::Message("GitHub user response had no id".to_owned()))?;
    Ok(SignedIn { login, user_id })
}

fn revoke_token(config: &AppConfig, token: &str) {
    let url = format!(
        "{}/applications/{}/token",
        config.api_base.trim_end_matches('/'),
        config.client_id
    );
    let body = serde_json::json!({ "access_token": token });
    let _ = ureq::delete(&url)
        .config()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", USER_AGENT)
        .header(
            "Authorization",
            &basic_auth(&config.client_id, &config.client_secret),
        )
        .force_send_body()
        .send_json(&body);
}

fn api_request(
    method: &str,
    url: &str,
    token: &str,
    body: Option<&Value>,
) -> Result<ApiPage, GitHubError> {
    let auth = format!("Bearer {token}");
    let mut response = match (method, body) {
        ("GET", _) => ureq::get(url)
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", USER_AGENT)
            .header("Authorization", &auth)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .call(),
        ("POST", Some(body)) => ureq::post(url)
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", USER_AGENT)
            .header("Authorization", &auth)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send_json(body),
        _ => {
            return Err(GitHubError::Message(format!(
                "unsupported GitHub method {method}"
            )));
        }
    }
    .map_err(|err| GitHubError::Message(format!("GitHub request failed: {err}")))?;
    let status = response.status();
    let next = response
        .headers()
        .get("link")
        .and_then(|value| value.to_str().ok())
        .and_then(next_link);
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|err| GitHubError::Message(format!("GitHub body: {err}")))?;
    if status.as_u16() == 401 {
        return Err(GitHubError::Message(
            "GitHub rejected the session. Sign in again.".to_owned(),
        ));
    }
    if !status.is_success() {
        return Err(GitHubError::Message(github_error_message(
            status.as_u16(),
            &text,
        )));
    }
    let value = serde_json::from_str(&text)
        .map_err(|err| GitHubError::Message(format!("GitHub JSON: {err}")))?;
    Ok(ApiPage { value, next })
}

fn github_error_message(status: u16, text: &str) -> String {
    let message = serde_json::from_str::<Value>(text).ok().and_then(|value| {
        value
            .get("message")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
    });
    match message {
        Some(message) => format!("GitHub returned {status}: {message}"),
        None => format!("GitHub returned {status}: {text}"),
    }
}

fn next_link(header: &str) -> Option<String> {
    for part in header.split(',') {
        let part = part.trim();
        if !(part.contains("rel=\"next\"") || part.contains("rel=next")) {
            continue;
        }
        let start = part.find('<')? + 1;
        let end = part[start..].find('>')? + start;
        return Some(part[start..end].to_owned());
    }
    None
}

fn needs_refresh(expires_at: Option<u64>) -> bool {
    expires_at.is_some_and(|expiry| now_secs().saturating_add(60) >= expiry)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

fn basic_auth(user: &str, password: &str) -> String {
    use base64::Engine;
    let raw = format!("{user}:{password}");
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(raw)
    )
}

fn urlencoding_lite(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (from_hex(bytes[i + 1]), from_hex(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn from_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::thread;

    use super::AppConfig;
    use super::sign_in;
    use crate::github::MemoryStore;
    use crate::github::TokenStore;

    #[test]
    fn loopback_sign_in_stores_the_user_token() {
        let github = MockGitHub::start();
        let config = AppConfig {
            client_id: "Iv1.test".to_owned(),
            client_secret: "secret".to_owned(),
            authorize_url: format!("{}/login/oauth/authorize", github.base),
            token_url: format!("{}/login/oauth/access_token", github.base),
            api_base: github.base.clone(),
        };
        let store = MemoryStore::default();
        let cancel = AtomicBool::new(false);
        let signed = sign_in(&config, &store, &cancel, |url| {
            let query = url.split_once('?').map_or("", |(_, query)| query);
            let mut redirect = None;
            let mut state = None;
            for pair in query.split('&') {
                let Some((key, value)) = pair.split_once('=') else {
                    continue;
                };
                match key {
                    "redirect_uri" => redirect = Some(super::percent_decode(value)),
                    "state" => state = Some(super::percent_decode(value)),
                    _ => {}
                }
            }
            let redirect = redirect
                .ok_or_else(|| super::GitHubError::Message("missing redirect".to_owned()))?;
            let state =
                state.ok_or_else(|| super::GitHubError::Message("missing state".to_owned()))?;
            let callback = format!("{redirect}?code=ok-code&state={state}");
            ureq::get(&callback)
                .call()
                .map_err(|err| super::GitHubError::Message(err.to_string()))?;
            Ok(())
        })
        .expect("sign-in");
        assert_eq!(signed.login, "octocat");
        let stored = store.load().expect("load").expect("session");
        assert_eq!(stored.access_token, "ghu_test");
        assert_eq!(stored.login, "octocat");
        drop(github);
    }

    struct MockGitHub {
        base: String,
        stop: Arc<AtomicBool>,
        thread: Option<thread::JoinHandle<()>>,
    }

    impl MockGitHub {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
            let addr = listener.local_addr().expect("addr");
            listener.set_nonblocking(true).expect("nonblocking");
            let stop = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&stop);
            let thread = thread::spawn(move || {
                while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let mut buf = [0_u8; 4096];
                            let n = stream.read(&mut buf).unwrap_or(0);
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let (status, body) = if req
                                .starts_with("POST /login/oauth/access_token")
                            {
                                (
                                    "200 OK",
                                    r#"{"access_token":"ghu_test","refresh_token":"ghr_test","expires_in":28800,"token_type":"bearer"}"#,
                                )
                            } else if req.starts_with("GET /user") {
                                ("200 OK", r#"{"login":"octocat","id":1}"#)
                            } else {
                                ("404 Not Found", r#"{"message":"no"}"#)
                            };
                            let response = format!(
                                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = stream.write_all(response.as_bytes());
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(std::time::Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                base: format!("http://{addr}"),
                stop,
                thread: Some(thread),
            }
        }
    }

    impl Drop for MockGitHub {
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}
