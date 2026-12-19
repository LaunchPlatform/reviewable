use super::client::Transport;
use super::{CLIENT_ID, Error, Result, check};
use serde::{Deserialize, Serialize};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Deserialize)]
#[serde(untagged)]
enum DeviceResponse {
    Ready(Challenge),
    Failed { error: String },
}

#[derive(Deserialize)]
struct Challenge {
    device_code: String,
    user_code: String,
    expires_in: u64,
    interval: u64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Exchange {
    Granted {
        access_token: String,
        refresh_token: String,
        expires_in: u64,
    },
    Failed {
        error: String,
    },
}

#[derive(Serialize, Deserialize)]
pub(super) struct Tokens {
    pub access: String,
    refresh: String,
    expires: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Tokens {
    pub(super) fn refresh_in(&self) -> Duration {
        Duration::from_secs(self.expires.saturating_sub(now().saturating_add(300)))
    }

    pub(super) fn refresh(&self, api: &impl Transport) -> Result<Self> {
        let reply = api.post(
            "oauth/access_token",
            &[
                ("client_id", CLIENT_ID),
                ("grant_type", "refresh_token"),
                ("refresh_token", &self.refresh),
            ],
        )?;
        granted(reply)
    }
}

fn granted(reply: Exchange) -> Result<Tokens> {
    match reply {
        Exchange::Granted {
            access_token,
            refresh_token,
            expires_in,
        } if !access_token.is_empty() && !refresh_token.is_empty() && expires_in > 300 => {
            Ok(Tokens {
                access: access_token,
                refresh: refresh_token,
                expires: now().saturating_add(expires_in),
            })
        }
        Exchange::Failed { error } => Err(match error.as_str() {
            "access_denied" => Error::Denied,
            "expired_token" | "bad_verification_code" => Error::CodeExpired,
            "bad_refresh_token" | "invalid_grant" => Error::Expired,
            "device_flow_disabled" | "incorrect_client_credentials" => Error::Configuration,
            _ => Error::Invalid,
        }),
        Exchange::Granted { .. } => Err(Error::Invalid),
    }
}

pub(super) fn authorize(
    api: &impl Transport,
    cancel: &AtomicBool,
    display: impl FnOnce(String),
) -> Result<Tokens> {
    poll_device(api, cancel, display, |duration| {
        let start = Instant::now();
        while start.elapsed() < duration {
            check(cancel)?;
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    })
}

pub(super) fn poll_device(
    api: &impl Transport,
    cancel: &AtomicBool,
    display: impl FnOnce(String),
    mut wait: impl FnMut(Duration) -> Result<()>,
) -> Result<Tokens> {
    let device = match api.post("device/code", &[("client_id", CLIENT_ID)])? {
        DeviceResponse::Ready(challenge) => challenge,
        DeviceResponse::Failed { error }
            if matches!(
                error.as_str(),
                "device_flow_disabled" | "incorrect_client_credentials"
            ) =>
        {
            return Err(Error::Configuration);
        }
        DeviceResponse::Failed { .. } => return Err(Error::Invalid),
    };
    let start = Instant::now();
    let lifetime = Duration::from_secs(device.expires_in);
    let mut interval = device.interval.max(1);
    display(device.user_code);
    loop {
        wait(Duration::from_secs(interval).min(lifetime.saturating_sub(start.elapsed())))?;
        check(cancel)?;
        if start.elapsed() >= lifetime {
            return Err(Error::CodeExpired);
        }
        let reply = api.post(
            "oauth/access_token",
            &[
                ("client_id", CLIENT_ID),
                ("device_code", &device.device_code),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ],
        )?;
        match reply {
            Exchange::Failed { error } if error == "authorization_pending" => (),
            Exchange::Failed { error } if error == "slow_down" => {
                interval = interval.saturating_add(5);
            }
            other => return granted(other),
        }
    }
}
