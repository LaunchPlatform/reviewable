//! Credential-free, single-hop public web reads for Ask AI.
use super::Result;
use std::{net::Ipv4Addr, sync::atomic::AtomicBool, time::Duration};
use url::Url;

const BLOCKED: &str = "Choose a public HTTPS URL without credentials or a custom port.";
const FAILED: &str = "Could not read this public web page.";

// Only use ordinary public IPv4 unicast. Do not allow alternative encodings,
// mapped addresses, NAT64, private DNS answers, redirects or proxy resolution.
fn public(ip: Ipv4Addr) -> bool {
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && !ip.is_multicast()
        && !matches!(
            ip.octets(),
            [0 | 127 | 240..=255, ..]
                | [100, 64..=127, ..]
                | [192, 0, 0, _]
                | [192, 88, 99, _]
                | [198, 18 | 19, ..]
        )
}

/// Canonical URL to show before asking for approval. Does not resolve DNS.
///
/// # Errors
/// Rejects non-HTTPS, credentials, fragments, IP literals and local names.
pub fn destination(raw: &str) -> Result<Url> {
    let url = Url::parse(raw).map_err(|_| BLOCKED)?;
    let host = url.domain().ok_or(BLOCKED)?;
    if raw.len() > 2048
        || url.scheme() != "https"
        || url.port().is_some()
        || url.password().is_some()
        || !url.username().is_empty()
        || url.fragment().is_some()
        || !host.contains('.')
        || host.ends_with('.')
        || host.ends_with(".localhost")
        || host
            .rsplit_once('.')
            .is_some_and(|(_, suffix)| suffix == "local")
    {
        return Err(BLOCKED);
    }
    Ok(url)
}

/// Read a bounded UTF-8 response from the approved URL without authentication.
///
/// # Errors
/// Returns a fixed message on cancellation, blocked destinations and HTTP errors.
pub fn fetch(raw: &str, cancel: &AtomicBool) -> Result<String> {
    let url = destination(raw)?;
    // Native provider exchanges already run inside a Tokio runtime.
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("review-web".into())
            .spawn_scoped(scope, move || {
                super::run(cancel, async {
                    tokio::time::timeout(Duration::from_secs(15), read(url))
                        .await
                        .map_err(|_| FAILED)?
                })
            })
            .map_err(|_| FAILED)?
            .join()
            .map_err(|_| FAILED)?
    })
}

async fn read(url: Url) -> Result<String> {
    let host = url.domain().ok_or(BLOCKED)?;
    let address = tokio::net::lookup_host((host, 443))
        .await
        .map_err(|_| FAILED)?
        .find(|a| matches!(a.ip(), std::net::IpAddr::V4(ip) if public(ip)))
        .ok_or(BLOCKED)?;
    let mut response = reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .resolve(host, address)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .map_err(|_| FAILED)?
        .get(url)
        .send()
        .await
        .map_err(|_| FAILED)?;
    if !response.status().is_success() {
        return Err(FAILED);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| FAILED)? {
        bytes.extend_from_slice(&chunk[..chunk.len().min(262_144 - bytes.len())]);
        if bytes.len() == 262_144 {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_reads_reject_local_targets_and_ambiguous_authorities() {
        for url in [
            "file:///tmp/page",
            "https://127.1/",
            "https://[::1]/",
            "https://0x7f000001/",
            "http://example.com",
            "https://user@example.com/",
            "https://example.com:8000/",
            "https://a.local/",
        ] {
            assert!(destination(url).is_err(), "{url}");
        }
        for ip in [
            "0.1.2.3",
            "10.1.1.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "192.168.1.2",
            "198.19.1.1",
            "224.0.0.1",
        ] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
        assert!(destination("https://docs.rs/serde/").is_ok());
        assert!(public(Ipv4Addr::new(8, 8, 8, 8)));
    }
}
