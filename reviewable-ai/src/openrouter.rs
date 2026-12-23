//! `OpenRouter`'s browser flow issues a user-owned API key, not a refresh token.
//! <https://github.com/OpenRouterTeam/docs/blob/main/guides/overview/auth/oauth.mdx>
use super::provider::{self, Result};
use oauth2::{CsrfToken, PkceCodeChallenge};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use url::Url;

/// API root to which the browser-issued key belongs.
pub const ROOT: &str = "https://openrouter.ai/api/v1";
const FAILED: &str = "OpenRouter sign-in failed. Try again or enter a key manually.";

struct Callback {
    host: String,
    path: String,
    state: CsrfToken,
}
impl Callback {
    fn code(&self, request: &str) -> Option<Result<String>> {
        let (headers, _) = request.split_once("\r\n\r\n")?;
        let mut lines = headers.split("\r\n");
        let resource = lines
            .next()?
            .strip_prefix("GET ")?
            .strip_suffix(" HTTP/1.1")?;
        let (path, query) = resource.split_once('?')?;
        let mut hosts = lines.filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("host").then(|| value.trim())
        });
        if hosts.next() != Some(&self.host) || hosts.next().is_some() || path != self.path {
            return None;
        }
        let mut code = None;
        let mut state = None;
        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            match key.as_ref() {
                "code" if code.is_none() && !value.is_empty() => code = Some(value.into_owned()),
                "state" if state.is_none() => state = Some(value.into_owned()),
                "error" => {
                    return Some(Err("Authorization denied. No credentials were exchanged."));
                }
                "code" | "state" => return None,
                _ => (),
            }
        }
        if state.as_ref() != Some(self.state.secret()) {
            return None;
        }
        code.map(Ok)
    }
    async fn receive(&self, mut socket: TcpStream) -> Option<Result<String>> {
        let mut bytes = [0; 8192];
        let mut len = 0;
        while !bytes[..len].windows(4).any(|w| w == b"\r\n\r\n") {
            let n = socket.read(&mut bytes[len..]).await.ok()?;
            if n == 0 {
                return None;
            }
            len += n;
        }
        let code = self.code(std::str::from_utf8(&bytes[..len]).ok()?);
        let response = if code.is_some() {
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'\r\nConnection: close\r\n\r\nReturn to Reviewable to finish connecting."
        } else {
            "HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n"
        };
        let _ = socket.write_all(response.as_bytes()).await;
        code
    }
}

/// Start a browser sign-in and return the issued key to the settings worker.
///
/// # Errors
/// Sign-in was cancelled, unavailable, denied or timed out.
pub fn connect(cancel: &std::sync::atomic::AtomicBool) -> Result<String> {
    provider::run(cancel, authorize())
}

async fn authorize() -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|_| FAILED)?;
    let port = listener.local_addr().map_err(|_| FAILED)?.port();
    // Reserve both localhost addresses before advertising a port to the browser.
    let ipv6 = TcpListener::bind((std::net::Ipv6Addr::LOCALHOST, port))
        .await
        .map_err(|_| FAILED)?;
    let callback = Callback {
        host: format!("localhost:{port}"),
        path: format!("/openrouter/{}", uuid::Uuid::new_v4()),
        state: CsrfToken::new_random(),
    };
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let mut url = Url::parse("https://openrouter.ai/auth").map_err(|_| FAILED)?;
    url.query_pairs_mut()
        .append_pair(
            "callback_url",
            &format!("http://{}{}", callback.host, callback.path),
        )
        .append_pair("key_label", "Reviewable")
        .append_pair("state", callback.state.secret())
        .append_pair("code_challenge", challenge.as_str())
        .append_pair("code_challenge_method", "S256");
    let (sender, mut failure) = tokio::sync::mpsc::channel(1);
    std::thread::Builder::new()
        .name("openrouter-browser".into())
        .spawn(move || {
            if webbrowser::open(url.as_str()).is_err() {
                let _ = sender.blocking_send(());
            }
        })
        .map_err(|_| FAILED)?;
    let code = loop {
        let connection = tokio::select! {
            Some(())=failure.recv()=>return Err("Browser unavailable. Enter a key manually."),
            accept=listener.accept()=>accept,
            accept=ipv6.accept()=>accept,
        };
        let (socket, _) = connection.map_err(|_| FAILED)?;
        if let Ok(Some(code)) =
            tokio::time::timeout(Duration::from_secs(2), callback.receive(socket)).await
        {
            break code?;
        }
    };
    drop(listener);
    drop(ipv6);
    let req = provider::client()?
        .post(format!("{ROOT}/auth/keys"))
        .json(&serde_json::json!({
            "code":code,"code_verifier":verifier.secret(),"code_challenge_method":"S256",
        }));
    let res = provider::checked(req).await.map_err(|_| FAILED)?;
    let data = provider::json_body(res).await.map_err(|_| FAILED)?;
    data["key"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or(FAILED)
}

#[cfg(test)]
mod tests {
    use super::{Callback, CsrfToken};
    #[test]
    fn only_one_code_bound_to_the_current_browser_attempt_is_accepted() {
        let callback = Callback {
            host: "localhost:5620".into(),
            path: "/openrouter/attempt".into(),
            state: CsrfToken::new("expected".into()),
        };
        let request = "GET /openrouter/attempt?code=abc&state=expected HTTP/1.1\r\nHost: localhost:5620\r\n\r\n";
        assert_eq!(callback.code(request).unwrap().ok().as_deref(), Some("abc"));
        let denied = request.replace("code=abc&state=expected", "error=access_denied");
        assert!(callback.code(&denied).unwrap().is_err());
        for bad in [
            request.replace("expected", "wrong"),
            request.replace("attempt", "stale"),
            request.replace("5620", "8080"),
            request.replace("abc", "one&code=two"),
            request.replace("GET", "POST"),
            request.replace("Host:", "Host: evil\r\nHost:"),
        ] {
            assert!(callback.code(&bad).is_none(), "accepted unrelated callback");
        }
    }
}
