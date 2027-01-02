//! Serializable API model configuration and root-scoped credentials.
use super::provider::Result;
use serde::{Deserialize, Serialize};

/// Wire protocol for a saved API model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    /// Chat Completions HTTP endpoint.
    #[default]
    ChatCompletions,
    /// AWS Bedrock Converse.
    BedrockConverse,
}

impl Protocol {
    /// Whether the linked provider was built with this protocol.
    pub fn supported(self) -> bool {
        self != Self::BedrockConverse || cfg!(feature = "bedrock")
    }
}

/// How to handle a model request for additional information.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Permission {
    /// Do not expose or accept the tool.
    Off,
    /// Request approval for each operation.
    #[default]
    Ask,
    /// Run automatically within the tool's documented scope.
    Allow,
}

/// Additional access beyond the question and its attachments.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Access {
    /// Read and search the active review snapshot. Off also disables
    /// chat history lookups, which otherwise require separate approval.
    pub files: Permission,
    /// Fetch public HTTPS resources.
    pub web: Permission,
    /// Manage session-local review proposals. Never grants publishing access.
    #[serde(default)]
    pub reviews: Permission,
}

/// Serializable destination for API inference. Credentials stay outside this record.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ApiModelConfig {
    /// Access policy for this model.
    pub access: Access,
    /// AWS service region.
    pub region: String,
    /// AWS profile selected by the reviewer.
    pub profile: String,
    /// Stable ID in the local model registry.
    pub id: usize,
    /// User-assigned name.
    pub display_name: String,
    /// API root, including any provider-specific path prefix.
    pub api_root: String,
    /// Provider model ID.
    pub provider_model_id: String,
    /// Request and response format.
    pub protocol: Protocol,
    /// Opaque keyring or session identifier scoped to the API root.
    pub credential_id: Option<String>,
    /// Whether this model has been disabled by the user.
    pub disabled: bool,
    /// Request incremental responses.
    pub stream: bool,
    /// Optional maximum output token count.
    pub limit: Option<u32>,
    /// Effective context size in tokens, including the response. None uses automatic detection.
    pub context_tokens: Option<u32>,
    /// Optional sampling temperature.
    pub temperature: Option<f32>,
}

impl std::fmt::Debug for ApiModelConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiModelConfig")
            .field("protocol", &self.protocol)
            .finish_non_exhaustive()
    }
}

impl ApiModelConfig {
    /// Whether this build and the saved settings permit using the model.
    pub fn available(&self) -> bool {
        !self.disabled && self.protocol.supported()
    }
    /// Destination label for chat history.
    pub fn description(&self) -> String {
        let mut label = format!(
            "{} · {} · {}",
            self.display_name, self.provider_model_id, self.api_root
        );
        if self.protocol == Protocol::BedrockConverse {
            label.push_str(" · ");
            label.push_str(&self.profile);
        }
        label
    }

    pub(super) fn key(&self, session: Option<String>) -> Result<Option<String>> {
        if session.is_some() {
            return Ok(session);
        }
        self.credential_id
            .as_ref()
            .map(|id| {
                self.entry(id)?
                    .get_password()
                    .map_err(|_| "Unlock your keyring or re-enter the session key.")
            })
            .transpose()
    }
    /// Normalize the destination before saving a model or accessing credentials.
    ///
    /// # Errors
    /// Reject invalid identifiers, generation options, unsafe roots and unsupported AWS settings.
    pub fn validate(&mut self) -> Result<()> {
        if let Some(id) = &self.credential_id {
            check_credential_id(id)?;
        }
        if self.limit.is_some_and(|n| !(1..=65536).contains(&n))
            || self.temperature.is_some_and(|t| !(0.0..=1.0).contains(&t))
        {
            return Err("Check the output token limit and temperature.");
        }
        self.api_root = self.api_root.trim().trim_end_matches('/').to_owned();
        self.display_name = self.display_name.trim().to_owned();
        self.provider_model_id = self.provider_model_id.trim().to_owned();
        if self.display_name.is_empty()
            || self.provider_model_id.is_empty()
            || self.display_name.len() > 100
            || self.provider_model_id.len() > 512
            || self
                .display_name
                .chars()
                .chain(self.provider_model_id.chars())
                .any(char::is_control)
        {
            return Err("Enter a display name and provider model ID.");
        }
        if self.protocol == Protocol::BedrockConverse {
            if self.credential_id.is_some()
                || self.region.len() > 40
                || self.region.contains("-iso")
                || ![
                    "af-", "ap-", "ca-", "cn-", "eu-", "il-", "me-", "mx-", "sa-", "us-",
                ]
                .iter()
                .any(|prefix| self.region.starts_with(prefix))
                || self.region.split('-').count() < 3
                || !self
                    .region
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || !self.region.ends_with(|c: char| c.is_ascii_digit())
                || self.profile.is_empty()
                || self.profile.len() > 128
                || !self
                    .profile
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            {
                return Err(
                    "Check AWS profile and region. API keys are not supported for Bedrock.",
                );
            }
            let domain = if self.region.starts_with("cn-") {
                "amazonaws.com.cn"
            } else {
                "amazonaws.com"
            };
            self.api_root = format!("https://bedrock-runtime.{}.{domain}", self.region);
            return Ok(());
        }
        let url = url::Url::parse(&self.api_root).map_err(|_| "Invalid API root.")?;
        let local = matches!(url.host(),Some(url::Host::Ipv4(ip)) if ip.is_loopback())
            || matches!(url.host(),Some(url::Host::Ipv6(ip)) if ip.is_loopback());
        if !(url.scheme() == "https" || local && url.scheme() == "http")
            || url.host().is_none()
            || self.api_root.contains(['@', '?', '#', '\\'])
            || self.api_root.chars().any(char::is_whitespace)
            || self.api_root.len() > 2048
        {
            return Err(
                "Use HTTPS or literal HTTP loopback, without credentials, query or fragment.",
            );
        }
        self.api_root = url.as_str().trim_end_matches('/').into();
        Ok(())
    }

    /// Store a newly generated credential for a validated destination.
    ///
    /// # Errors
    /// The OS keyring is unavailable or rejected the write.
    pub fn store_key(&self, key: &str) -> Result<()> {
        let id = self
            .credential_id
            .as_deref()
            .ok_or("Missing credential identifier.")?;
        self.entry(id)?
            .set_password(key)
            .map_err(|_| "Cannot store key. Choose session only or unlock your keyring.")
    }

    /// Remove an obsolete credential after a replacement registry has been persisted.
    ///
    /// # Errors
    /// The OS keyring is unavailable or rejected the deletion.
    pub fn delete_key(&self) -> Result<()> {
        if let Some(id) = &self.credential_id {
            self.entry(id)?
                .delete_credential()
                .map_err(|_| "Cannot remove saved key.")?;
        }
        Ok(())
    }

    fn entry(&self, id: &str) -> Result<keyring::Entry> {
        check_credential_id(id)?;
        keyring::Entry::new(
            "com.launchplatform.reviewable.ai",
            &format!("{id}:{}", self.api_root),
        )
        .map_err(|_| "Keyring unavailable. Try session only.")
    }
}

// Keep the existing id:root keyring namespace unambiguous, including for
// non-UUID identifiers in old records and for direct keyring operations.
fn check_credential_id(id: &str) -> Result<()> {
    if id.is_empty() || id.contains(':') || id.chars().any(char::is_control) {
        return Err("Invalid credential identifier.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::ApiModelConfig;

    fn target() -> ApiModelConfig {
        ApiModelConfig {
            display_name: "Local".into(),
            provider_model_id: "example".into(),
            api_root: "https://two.test".into(),
            credential_id: Some("legacy-id".into()),
            ..ApiModelConfig::default()
        }
    }

    #[test]
    fn api_config_round_trip_preserves_destination_and_credential_reference() {
        let saved = serde_json::to_value(target()).unwrap();
        assert_eq!(saved["protocol"], "chat_completions");
        assert_eq!(saved["credential_id"], "legacy-id");
        let model: ApiModelConfig = serde_json::from_value(saved).unwrap();
        assert_eq!(model.api_root, "https://two.test");
        assert_eq!(model.provider_model_id, "example");
    }

    #[test]
    fn credential_scope_cannot_be_shifted_into_the_identifier() {
        let mut original = target();
        original.api_root = "https://one.test/:https://two.test".into();
        original.validate().unwrap();

        let mut alias = target();
        alias.credential_id = Some("legacy-id:https://one.test/".into());
        assert!(alias.validate().is_err(), "ambiguous keyring account");
    }

    #[test]
    fn generation_options_are_checked_without_a_ui_registry() {
        for limit in [0, 65537, u32::MAX] {
            let mut model = ApiModelConfig {
                limit: Some(limit),
                ..target()
            };
            assert!(model.validate().is_err(), "accepted limit {limit}");
        }
        for temperature in [-0.1, 1.1, f32::NAN] {
            let mut model = ApiModelConfig {
                temperature: Some(temperature),
                ..target()
            };
            assert!(
                model.validate().is_err(),
                "accepted temperature {temperature}"
            );
        }
        let mut valid = ApiModelConfig {
            limit: Some(65536),
            temperature: Some(1.0),
            ..target()
        };
        valid.validate().unwrap();
    }
}
