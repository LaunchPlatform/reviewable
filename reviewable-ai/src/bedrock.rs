//! Bedrock uses an explicit profile and regional service client. Never use the default credential chain.
use super::{models::ApiModelConfig, provider::Result};
use aws_config::profile::ProfileFileCredentialsProvider;
use aws_runtime::env_config::file::{EnvConfigFileKind, EnvConfigFiles};
use aws_sdk_bedrockruntime as sdk;
use sdk::{
    config::{Region, retry::RetryConfig, timeout::TimeoutConfig},
    error::ProvideErrorMetadata,
    types::{
        ContentBlock, ContentBlockDelta, ConversationRole, ConverseStreamOutput,
        InferenceConfiguration, Message, SystemContentBlock,
    },
};
use std::time::Duration;

const PROFILE: &str =
    "Check the AWS profile. For IAM Identity Center, renew access with aws sso login.";
const BAD: &str = "Unexpected Bedrock reply. Check that this model supports Converse.";

fn profile_files() -> Result<EnvConfigFiles> {
    if std::env::vars_os().any(|(key, _)| {
        key.to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("AWS_ENDPOINT_URL")
    }) {
        return Err("Unset AWS endpoint overrides before connecting to Bedrock.");
    }
    let home = directories::BaseDirs::new()
        .ok_or(PROFILE)?
        .home_dir()
        .join(".aws");
    let read = |var: &str, name: &str| {
        let path = std::env::var_os(var).map_or_else(|| home.join(name), std::path::PathBuf::from);
        if !path.is_absolute() {
            return Err(PROFILE);
        }
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(_) => Err(PROFILE),
        }
    };
    Ok(EnvConfigFiles::builder()
        .with_contents(
            EnvConfigFileKind::Config,
            read("AWS_CONFIG_FILE", "config")?,
        )
        .with_contents(
            EnvConfigFileKind::Credentials,
            read("AWS_SHARED_CREDENTIALS_FILE", "credentials")?,
        )
        .build())
}

#[expect(
    clippy::default_trait_access,
    reason = "aws-config does not re-export the internal Fs and Env shim types"
)]
async fn validate_profile(files: &EnvConfigFiles, name: &str) -> Result<()> {
    let profiles = aws_config::profile::load(
        &Default::default(),
        &Default::default(),
        files,
        Some(name.to_owned().into()),
    )
    .await
    .map_err(|_| PROFILE)?;
    let profile = profiles.get_profile(name).ok_or(PROFILE)?;
    if [
        "role_arn",
        "login_session",
        "credential_process",
        "credential_source",
        "source_profile",
        "web_identity_token_file",
        "endpoint_url",
        "services",
        "aws_bearer_token_bedrock",
    ]
    .iter()
    .any(|k| profile.get(k).is_some())
    {
        return Err(
            "Use a direct AWS credentials or IAM Identity Center profile without endpoint overrides.",
        );
    }
    Ok(())
}
pub(crate) async fn client(m: &ApiModelConfig) -> Result<sdk::Client> {
    let files = profile_files()?;
    validate_profile(&files, &m.profile).await?;
    let credentials = ProfileFileCredentialsProvider::builder()
        .profile_files(files)
        .profile_name(m.profile.clone())
        .build();
    Ok(configured(m, credentials))
}

pub(crate) fn configured(
    m: &ApiModelConfig,
    credentials: impl sdk::config::ProvideCredentials + 'static,
) -> sdk::Client {
    let config = sdk::Config::builder()
        .behavior_version_latest()
        .region(Region::new(m.region.clone()))
        .endpoint_url(&m.api_root)
        .credentials_provider(credentials)
        .retry_config(RetryConfig::standard().with_max_attempts(1))
        .timeout_config(
            TimeoutConfig::builder()
                .connect_timeout(Duration::from_secs(10))
                .read_timeout(Duration::from_secs(60))
                .build(),
        )
        .build();
    sdk::Client::from_conf(config)
}

fn service_error(code: Option<&str>) -> &'static str {
    match code {
        Some("AccessDeniedException") => {
            "Bedrock access denied. Check model access and InvokeModel permissions."
        }
        Some("ValidationException" | "ResourceNotFoundException") => {
            "Check the region, model ID, inference profile and Converse support."
        }
        Some("ThrottlingException" | "ServiceQuotaExceededException") => {
            "Bedrock quota reached. Wait before retrying."
        }
        Some("ModelTimeoutException") => "Bedrock model timed out.",
        Some("ExpiredTokenException" | "UnrecognizedClientException") | None => PROFILE,
        _ => "Bedrock request failed. Check the region and service status.",
    }
}
pub(crate) fn failure<E: ProvideErrorMetadata>(e: &sdk::error::SdkError<E>) -> &'static str {
    use sdk::error::SdkError;
    match e {
        SdkError::ServiceError(service) => service_error(service.err().code()),
        SdkError::TimeoutError(_) => "Bedrock timed out.",
        SdkError::DispatchFailure(_) => {
            "Bedrock connection failed. Check credentials, region and network."
        }
        SdkError::ConstructionFailure(_) => PROFILE,
        _ => BAD,
    }
}
pub(crate) fn finish(reason: &str, text: String) -> Result<String> {
    match reason {
        "end_turn" | "stop_sequence" if !text.trim().is_empty() => Ok(text),
        "guardrail_intervened" | "content_filtered" => Err("Bedrock filtered the response."),
        "max_tokens" | "model_context_window_exceeded" => Err("Bedrock reached the token limit."),
        _ => Err(BAD),
    }
}

pub(crate) fn inference(m: &ApiModelConfig) -> InferenceConfiguration {
    InferenceConfiguration::builder()
        .set_max_tokens(m.limit.and_then(|n| i32::try_from(n).ok()))
        .set_temperature(m.temperature)
        .build()
}

pub(crate) fn messages(prompt: crate::provider::Prompt<'_>) -> Result<Vec<Message>> {
    prompt
        .messages()
        .map(|(role, text)| {
            Message::builder()
                .role(if role == "assistant" {
                    ConversationRole::Assistant
                } else {
                    ConversationRole::User
                })
                .content(ContentBlock::Text(text.to_owned()))
                .build()
                .map_err(|_| BAD)
        })
        .collect()
}

pub(super) async fn send(
    m: &ApiModelConfig,
    system: &str,
    prompt: crate::provider::Prompt<'_>,
    update: impl FnMut(&str),
    usage: &crate::provider::UsageLog,
) -> Result<String> {
    converse(&client(m).await?, m, system, prompt, update, usage).await
}
async fn converse(
    client: &sdk::Client,
    m: &ApiModelConfig,
    system: &str,
    prompt: crate::provider::Prompt<'_>,
    mut update: impl FnMut(&str),
    usage: &crate::provider::UsageLog,
) -> Result<String> {
    let input = messages(prompt)?;
    let system = (!system.is_empty()).then(|| vec![SystemContentBlock::Text(system.into())]);
    let config = inference(m);
    let mut text = String::new();
    if !m.stream {
        let response = client
            .converse()
            .model_id(&m.provider_model_id)
            .set_messages(Some(input))
            .set_system(system)
            .inference_config(config)
            .send()
            .await
            .map_err(|e| failure(&e))?;
        usage.record(crate::provider::InputUsage::bedrock(response.usage()));
        let message = response
            .output()
            .ok_or(BAD)?
            .as_message()
            .map_err(|_| BAD)?;
        if message.role() != &ConversationRole::Assistant {
            return Err(BAD);
        }
        for block in message.content() {
            if let ContentBlock::Text(part) = block {
                append(&mut text, part)?;
            }
        }
        return finish(response.stop_reason().as_str(), text);
    }
    let mut response = client
        .converse_stream()
        .model_id(&m.provider_model_id)
        .set_messages(Some(input))
        .set_system(system)
        .inference_config(config)
        .send()
        .await
        .map_err(|e| failure(&e))?;
    let mut started = false;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(60), response.stream.recv())
            .await
            .map_err(|_| "Bedrock stream timed out.")?
            .map_err(|_| "Bedrock stream interrupted.")?
            .ok_or(BAD)?;
        match event {
            ConverseStreamOutput::MessageStart(start) => {
                if started || start.role() != &ConversationRole::Assistant {
                    return Err(BAD);
                }
                started = true;
            }
            _ if !started => return Err(BAD),
            ConverseStreamOutput::ContentBlockDelta(delta) => {
                if let Some(ContentBlockDelta::Text(part)) = delta.delta() {
                    append(&mut text, part)?;
                    update(part);
                }
            }
            ConverseStreamOutput::MessageStop(stop) => {
                let answer = finish(stop.stop_reason().as_str(), text)?;
                // ConverseStream sends usage after messageStop. A missing
                // metadata frame must not invalidate a completed answer.
                let report = match tokio::time::timeout(
                    Duration::from_secs(1),
                    response.stream.recv(),
                )
                .await
                {
                    Ok(Ok(Some(ConverseStreamOutput::Metadata(m)))) => {
                        crate::provider::InputUsage::bedrock(m.usage())
                    }
                    _ => crate::provider::InputUsage::default(),
                };
                usage.record(report);
                return Ok(answer);
            }
            _ => (),
        }
    }
}
pub(crate) fn append(text: &mut String, part: &str) -> Result<()> {
    if text.len() + part.len() > 1024 * 1024 {
        return Err("Bedrock response exceeds 1 MiB.");
    }
    text.push_str(part);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{EnvConfigFileKind, EnvConfigFiles, finish, validate_profile};
    #[tokio::test(flavor = "current_thread")]
    async fn profile_policy_rejects_indirect_credentials_and_overrides() {
        for (extra, expected) in [
            ("", true),
            ("source_profile = other", false),
            ("credential_process = helper", false),
            ("endpoint_url = https://other.test", false),
        ] {
            let files = EnvConfigFiles::builder()
                .with_contents(
                    EnvConfigFileKind::Config,
                    format!("[profile chosen]\nregion = us-west-2\nsso_session = local\n{extra}\n"),
                )
                .build();
            assert_eq!(validate_profile(&files, "chosen").await.is_ok(), expected);
            assert!(validate_profile(&files, "missing").await.is_err());
        }
    }
    #[tokio::test(flavor = "current_thread")]
    async fn sdk_signs_for_selected_region_and_decodes_converse() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let m = super::ApiModelConfig {
            api_root: format!("http://{}", listener.local_addr().unwrap()),
            region: "us-west-2".into(),
            provider_model_id: "fixture".into(),
            ..super::ApiModelConfig::default()
        };
        let creds =
            super::sdk::config::Credentials::new("fixture", "fake-secret", None, None, "test");
        let client = super::configured(&m, creds);
        let server = async {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut data = Vec::new();
            let mut part = [0; 4096];
            loop {
                let len = socket.read(&mut part).await.unwrap();
                assert_ne!(len, 0);
                data.extend_from_slice(&part[..len]);
                if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n")
                    && serde_json::from_slice::<serde_json::Value>(&data[pos + 4..]).is_ok()
                {
                    break;
                }
            }
            let raw = String::from_utf8(data).unwrap().to_lowercase();
            assert!(raw.starts_with("post /model/fixture/converse "));
            assert!(raw.contains("authorization: aws4-hmac-sha256"));
            assert!(raw.contains("/us-west-2/bedrock/aws4_request"));
            let body: serde_json::Value =
                serde_json::from_str(raw.split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(
                body["messages"],
                serde_json::json!([
                    {"role":"user","content":[{"text":"earlier question"}]},
                    {"role":"assistant","content":[{"text":"earlier answer"}]},
                    {"role":"user","content":[{"text":"test question"}]}
                ])
            );
            let body = r#"{"output":{"message":{"role":"assistant","content":[{"text":"fixture answer"}]}},"stopReason":"end_turn","usage":{"inputTokens":1,"outputTokens":2,"totalTokens":3},"metrics":{"latencyMs":1}}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        };
        let history = [crate::provider::Turn {
            user: "earlier question".into(),
            assistant: "earlier answer".into(),
        }];
        let usage = crate::provider::UsageLog::default();
        let request = Box::pin(super::converse(
            &client,
            &m,
            crate::provider::SYSTEM,
            crate::provider::Prompt {
                text: "test question",
                history: &history,
            },
            |_| {},
            &usage,
        ));
        let ((), reply) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            tokio::join!(server, request)
        })
        .await
        .unwrap();
        assert_eq!(reply.unwrap(), "fixture answer");
        assert_eq!(usage.snapshot().input, Some(1));
    }

    #[test]
    fn filtered_or_truncated_bedrock_text_is_not_completed() {
        for reason in [
            "content_filtered",
            "guardrail_intervened",
            "max_tokens",
            "tool_use",
        ] {
            assert!(
                finish(reason, "partial".into()).is_err(),
                "accepted {reason}"
            );
        }
    }
}
