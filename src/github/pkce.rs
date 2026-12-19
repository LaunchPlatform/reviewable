//! PKCE verifier, S256 challenge, and OAuth `state`.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::Digest;
use sha2::Sha256;

use super::oauth::GitHubError;

/// Random PKCE pair and CSRF `state` for one sign-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Pkce {
    pub(super) verifier: String,
    pub(super) challenge: String,
    pub(super) state: String,
}

impl Pkce {
    pub(super) fn generate() -> Result<Self, GitHubError> {
        let verifier = random_url_token(32)?;
        let challenge = s256_challenge(&verifier);
        let state = random_url_token(16)?;
        Ok(Self {
            verifier,
            challenge,
            state,
        })
    }
}

/// RFC 7636 S256: `BASE64URL(SHA256(verifier))` with no padding.
pub(super) fn s256_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

fn random_url_token(bytes: usize) -> Result<String, GitHubError> {
    let mut buf = vec![0_u8; bytes];
    getrandom::fill(&mut buf).map_err(|err| GitHubError::Message(format!("random: {err}")))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

#[cfg(test)]
mod tests {
    use super::s256_challenge;

    #[test]
    fn rfc_7636_s256_example() {
        // RFC 7636 appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            s256_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }
}
