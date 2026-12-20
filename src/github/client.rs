//! Only these two GitHub hosts receive credentials. Never follow redirects.
use super::{Error, Result};
use serde::de::DeserializeOwned;
use std::time::Duration;

pub(super) trait Transport {
    fn post<T: DeserializeOwned>(&self, path: &str, fields: &[(&str, &str)]) -> Result<T>;
    fn get<T: DeserializeOwned>(&self, path: &str, token: &str) -> Result<T>;
}

pub(super) struct Client(ureq::Agent);

impl Client {
    pub(super) fn new() -> Self {
        Self(
            ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(15)))
                .max_redirects(0)
                .user_agent("Reviewable-Desktop")
                .http_status_as_error(false)
                .build()
                .into(),
        )
    }
}

fn decode<T: DeserializeOwned>(
    response: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<T> {
    let mut response = response.map_err(|_| Error::Network)?;
    match response.status().as_u16() {
        // OAuth servers can return a structured error with HTTP 400.
        200 | 400 => response.body_mut().read_json().map_err(|_| Error::Invalid),
        401 => Err(Error::Expired),
        403 | 429 => Err(Error::Restricted),
        _ => Err(Error::Network),
    }
}

impl Transport for Client {
    fn post<T: DeserializeOwned>(&self, path: &str, fields: &[(&str, &str)]) -> Result<T> {
        decode(
            self.0
                .post(format!("https://github.com/login/{path}"))
                .header("Accept", "application/json")
                .send_form(fields.iter().copied()),
        )
    }
    fn get<T: DeserializeOwned>(&self, path: &str, token: &str) -> Result<T> {
        decode(
            self.0
                .get(format!("https://api.github.com{path}"))
                .header("Accept", "application/vnd.github+json")
                .header("Authorization", format!("Bearer {token}"))
                .call(),
        )
    }
}
