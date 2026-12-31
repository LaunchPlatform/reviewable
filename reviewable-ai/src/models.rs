//! Serializable direct model configuration and root-scoped credentials.
use super::provider::Result;
use serde::{Deserialize, Serialize};

/// Wire protocol for a saved direct model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Protocol {
    /// Chat Completions HTTP endpoint.
    #[default]
    #[serde(alias = "Messages")]
    Compatible,
    /// AWS Bedrock Converse.
    Bedrock,
}

impl Protocol {
    /// Whether the linked provider was built with this protocol.
    pub fn supported(self) -> bool {
        self != Self::Bedrock || cfg!(feature = "bedrock")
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
    /// Read and search the active review snapshot.
    pub files: Permission,
    /// Fetch public HTTPS resources.
    pub web: Permission,
}

/// Serializable destination for direct inference. Credentials stay outside this record.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Target {
    /// Access policy for this model.
    #[serde(default)]
    pub access: Access,
    #[serde(default)]
    /// AWS service region.
    pub region: String,
    #[serde(default)]
    /// AWS profile selected by the reviewer.
    pub profile: String,
    /// Stable ID in the local model registry.
    pub id: usize,
    /// User-assigned name.
    pub name: String,
    /// API root, including any provider-specific path prefix.
    pub root: String,
    /// Provider model ID.
    pub model: String,
    /// Request and response format.
    pub protocol: Protocol,
    /// Opaque keyring or session identifier scoped to the API root.
    pub credential: Option<String>,
    /// Whether this model has been disabled by the user.
    pub disabled: bool,
    #[serde(default)]
    /// Request incremental responses.
    pub stream: bool,
    /// Optional maximum output token count.
    pub limit: Option<u32>,
    /// Effective context size in tokens, including the response. None uses automatic detection.
    #[serde(default)]
    pub context_tokens: Option<u32>,
    /// Optional sampling temperature.
    pub temperature: Option<f32>,
}

impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Target")
            .field("protocol", &self.protocol)
            .finish_non_exhaustive()
    }
}

impl Target {
    /// Whether this build and the saved settings permit using the model.
    pub fn available(&self) -> bool {
        !self.disabled && self.protocol.supported()
    }
    /// Destination label for chat history.
    pub fn description(&self) -> String {
        let mut label = format!("{} · {} · {}", self.name, self.model, self.root);
        if self.protocol == Protocol::Bedrock {
            label.push_str(" · ");
            label.push_str(&self.profile);
        }
        label
    }

    pub(super) fn key(&self, session: Option<String>) -> Result<Option<String>> {
        if session.is_some() {
            return Ok(session);
        }
        self.credential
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
        if let Some(id) = &self.credential {
            check_credential_id(id)?;
        }
        if self.limit.is_some_and(|n| !(1..=65536).contains(&n))
            || self.temperature.is_some_and(|t| !(0.0..=1.0).contains(&t))
        {
            return Err("Check the output token limit and temperature.");
        }
        self.root = self.root.trim().trim_end_matches('/').to_owned();
        self.name = self.name.trim().to_owned();
        self.model = self.model.trim().to_owned();
        if self.name.is_empty()
            || self.model.is_empty()
            || self.name.len() > 100
            || self.model.len() > 512
            || self
                .name
                .chars()
                .chain(self.model.chars())
                .any(char::is_control)
        {
            return Err("Enter a display name and provider model ID.");
        }
        if self.protocol == Protocol::Bedrock {
            if self.credential.is_some()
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
            self.root = format!("https://bedrock-runtime.{}.{domain}", self.region);
            return Ok(());
        }
        let url = url::Url::parse(&self.root).map_err(|_| "Invalid API root.")?;
        let local = matches!(url.host(),Some(url::Host::Ipv4(ip)) if ip.is_loopback())
            || matches!(url.host(),Some(url::Host::Ipv6(ip)) if ip.is_loopback());
        if !(url.scheme() == "https" || local && url.scheme() == "http")
            || url.host().is_none()
            || self.root.contains(['@', '?', '#', '\\'])
            || self.root.chars().any(char::is_whitespace)
            || self.root.len() > 2048
        {
            return Err(
                "Use HTTPS or literal HTTP loopback, without credentials, query or fragment.",
            );
        }
        self.root = url.as_str().trim_end_matches('/').into();
        Ok(())
    }

    /// Store a newly generated credential for a validated destination.
    ///
    /// # Errors
    /// The OS keyring is unavailable or rejected the write.
    pub fn store_key(&self, key: &str) -> Result<()> {
        let id = self
            .credential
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
        if let Some(id) = &self.credential {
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
            &format!("{id}:{}", self.root),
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
    use super::Target;

    fn target() -> Target {
        Target {
            name: "Local".into(),
            model: "example".into(),
            root: "https://two.test".into(),
            credential: Some("legacy-id".into()),
            ..Target::default()
        }
    }

    #[test]
    fn old_profiles_drop_tool_preferences_and_use_chat_completions() {
        let mut saved = serde_json::to_value(target()).unwrap();
        saved["protocol"] = "Messages".into();
        for mode in ["Off", "Json", "Native"] {
            saved["mode"] = mode.into();
            let model: Target = serde_json::from_value(saved.clone()).unwrap();
            assert_eq!(model.protocol, super::Protocol::Compatible);
            let updated = serde_json::to_value(model).unwrap();
            assert!(updated.get("mode").is_none());
            assert_eq!(updated["root"], saved["root"]);
        }
    }

    #[test]
    fn credential_scope_cannot_be_shifted_into_the_identifier() {
        let mut original = target();
        original.root = "https://one.test/:https://two.test".into();
        original.validate().unwrap();

        let mut alias = target();
        alias.credential = Some("legacy-id:https://one.test/".into());
        assert!(alias.validate().is_err(), "ambiguous keyring account");
    }

    #[test]
    fn generation_options_are_checked_without_a_ui_registry() {
        for limit in [0, 65537, u32::MAX] {
            let mut model = Target {
                limit: Some(limit),
                ..target()
            };
            assert!(model.validate().is_err(), "accepted limit {limit}");
        }
        for temperature in [-0.1, 1.1, f32::NAN] {
            let mut model = Target {
                temperature: Some(temperature),
                ..target()
            };
            assert!(
                model.validate().is_err(),
                "accepted temperature {temperature}"
            );
        }
        let mut valid = Target {
            limit: Some(65536),
            temperature: Some(1.0),
            ..target()
        };
        valid.validate().unwrap();
    }
}
