//! API inference. All I/O and response parsing stays on a cancellable worker.
pub mod context;
pub mod tools;
mod usage;
pub use usage::{InputUsage, UsageLog};
pub mod web;
pub use super::models::{Access, ApiModelConfig, Permission, Protocol};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Display-safe errors for worker results.
pub type Result<T> = std::result::Result<T, &'static str>;
/// Default instruction for Ask AI requests through an API provider.
pub const SYSTEM: &str = include_str!("review-guide.md");
const MAX: usize = 1024 * 1024;
// Providers can send a full JSON envelope for every token. Bound that traffic
// separately from the decoded answer and the line buffered for parsing.
const MAX_STREAM_BYTES: usize = 64 * 1024 * 1024;
const INVALID: &str = "Unexpected provider response. Check the model ID and API protocol.";
const TIMEOUT: &str = "Request timed out. Check the server or try a smaller selection.";
const NETWORK: &str = "Connection failed. Check the API root, TLS certificate and server.";
const TRUNCATED: &str =
    "Provider stopped at the output limit. Increase the limit or ask a shorter question.";
const REFUSED: &str = "The provider declined this request.";

/// A completed exchange, without hidden reasoning or tool transcripts.
#[derive(Clone, serde::Serialize)]
pub struct Turn {
    /// Original user input, including any attached source.
    pub user: String,
    /// Visible reply.
    pub assistant: String,
}
impl std::fmt::Debug for Turn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Turn").finish_non_exhaustive()
    }
}

impl Turn {
    /// Conservative allowance for roles and message framing.
    pub fn cost(&self) -> usize {
        self.user.len() + self.assistant.len() + 128
    }
}

/// A request-local view of the conversation.
#[derive(Clone, Copy)]
pub struct Prompt<'a> {
    /// Completed turns in chronological order.
    pub history: &'a [Turn],
    /// New question.
    pub text: &'a str,
}
impl std::fmt::Debug for Prompt<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prompt").finish_non_exhaustive()
    }
}

impl<'a> From<&'a str> for Prompt<'a> {
    fn from(text: &'a str) -> Self {
        Self { history: &[], text }
    }
}
impl<'a> Prompt<'a> {
    pub(crate) fn messages(self) -> impl Iterator<Item = (&'static str, &'a str)> {
        self.history
            .iter()
            .flat_map(|turn| {
                [
                    ("user", turn.user.as_str()),
                    ("assistant", turn.assistant.as_str()),
                ]
            })
            .chain([("user", self.text)])
    }
}

/// Send the supplied system and user messages verbatim. An empty system
/// message omits that role. Uses the same destination and credential checks.
pub fn custom<'a>(
    target: &'a ApiModelConfig,
    session_key: Option<String>,
    system: &'a str,
) -> impl crate::Backend {
    conversation(target, session_key, system, &[])
}

/// Send an API request with the supplied conversation prefix.
pub fn conversation<'a>(
    target: &'a ApiModelConfig,
    session_key: Option<String>,
    system: &'a str,
    history: &'a [Turn],
) -> impl crate::Backend {
    measured_conversation(target, session_key, system, history, UsageLog::default())
}

/// Record provider usage for the supplied conversation.
pub fn measured_conversation<'a>(
    target: &'a ApiModelConfig,
    session_key: Option<String>,
    system: &'a str,
    history: &'a [Turn],
    usage: UsageLog,
) -> impl crate::Backend {
    ApiBackend {
        usage,
        history,
        system,
        target,
        session_key,
    }
}

struct ApiBackend<'a> {
    usage: UsageLog,
    history: &'a [Turn],
    system: &'a str,
    target: &'a ApiModelConfig,
    session_key: Option<String>,
}

impl crate::Backend for ApiBackend<'_> {
    fn answer(self, prompt: &str, cancel: &AtomicBool, update: impl FnMut(&str)) -> Result<String> {
        let target = self.target;
        let key = validated_key(target, self.session_key, cancel)?;
        run(
            cancel,
            send(
                target,
                key.as_deref(),
                self.system,
                Prompt {
                    history: self.history,
                    text: prompt,
                },
                update,
                &self.usage,
            ),
        )
    }
}

fn validated_key(
    original: &ApiModelConfig,
    session_key: Option<String>,
    cancel: &AtomicBool,
) -> Result<Option<String>> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled");
    }
    let mut target = original.clone();
    target.validate()?;
    if !target.available()
        || target.api_root != original.api_root
        || target.provider_model_id != original.provider_model_id
    {
        return Err("Model disabled or destination changed. Select a model again.");
    }
    let key = target.key(session_key)?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled");
    }
    Ok(key)
}

pub(super) fn run<T>(cancel: &AtomicBool, task: impl Future<Output = Result<T>>) -> Result<T> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| NETWORK)?;
    runtime.block_on(async{
        let stop=async{
            while !cancel.load(Ordering::Relaxed){tokio::time::sleep(Duration::from_millis(40)).await;}
        };
        tokio::pin!(task);
        let guarded=std::future::poll_fn(|cx|{
            if cancel.load(Ordering::Relaxed){return std::task::Poll::Ready(Err("Cancelled"));}
            task.as_mut().poll(cx)
        });
        tokio::select!{
            biased;
            ()=stop=>Err("Cancelled"),
            result=tokio::time::timeout(Duration::from_secs(300),guarded)=>result.unwrap_or(Err(TIMEOUT)),
        }
    })
}

pub(super) fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| NETWORK)
}
fn network(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() { TIMEOUT } else { NETWORK }
}

pub(super) async fn checked(request: reqwest::RequestBuilder) -> Result<reqwest::Response> {
    checked_with_hint(
        request,
        "Request rejected. Check model options and context size.",
    )
    .await
}

async fn checked_with_hint(
    request: reqwest::RequestBuilder,
    rejection: &'static str,
) -> Result<reqwest::Response> {
    let res = request.send().await.map_err(|e| network(&e))?;
    match res.status().as_u16() {
        200..=299 => Ok(res),
        300..=399 => Err("Redirect blocked. Configure the final API root directly."),
        401 => Err("Authentication failed. Replace the API key."),
        403 => Err("Access denied. Check your model permissions."),
        404 => Err("API route or model not found."),
        429 => Err("Rate limit exceeded. Wait before retrying."),
        400 | 413 | 422 => Err(rejection),
        _ => Err("Provider unavailable. Try again later."),
    }
}

pub(super) async fn json_body(mut response: reqwest::Response) -> Result<Value> {
    let mut bytes = vec![];
    while let Some(chunk) = response.chunk().await.map_err(|e| network(&e))? {
        if bytes.len() + chunk.len() > MAX {
            return Err("Response exceeds 1 MiB.");
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| INVALID)
}

/// Credential-free request body for diagnostics. For Bedrock this describes
/// Converse input before SDK serialization (model ID lives in the URL).
pub fn payload(m: &ApiModelConfig, system: &str, prompt: Prompt<'_>) -> Value {
    let mut messages = Vec::new();
    if m.protocol != Protocol::BedrockConverse && !system.is_empty() {
        messages.push(json!({"role":"system","content":system}));
    }
    for (role, text) in prompt.messages() {
        let content = if m.protocol == Protocol::BedrockConverse {
            json!([{"text":text}])
        } else {
            json!(text)
        };
        messages.push(json!({"role":role,"content":content}));
    }
    if m.protocol == Protocol::BedrockConverse {
        let mut config = json!({});
        if let Some(n) = m.limit {
            config["maxTokens"] = json!(n);
        }
        if let Some(t) = m.temperature {
            config["temperature"] = json!(t);
        }
        let mut body = json!({"messages":messages,"inferenceConfig":config});
        if !system.is_empty() {
            body["system"] = json!([{"text":system}]);
        }
        return body;
    }
    let mut body = json!({"model":m.provider_model_id});
    body["messages"] = Value::Array(messages);
    if let Some(limit) = m.limit {
        body["max_tokens"] = json!(limit);
    }
    if let Some(value) = m.temperature {
        body["temperature"] = json!(value);
    }
    if m.stream {
        body["stream"] = json!(true);
    }
    body
}

fn authorize(key: Option<&str>, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    match key {
        Some(key) => req.bearer_auth(key),
        None => req,
    }
}

fn finish(reason: &Value) -> Result<()> {
    match reason.as_str() {
        Some("length") => Err(TRUNCATED),
        Some("refusal" | "content_filter") => Err(REFUSED),
        Some("stop") | None => Ok(()),
        _ => Err(INVALID),
    }
}
fn answer(data: &Value) -> Result<String> {
    let choice = &data["choices"][0];
    finish(&choice["finish_reason"])?;
    let msg = &choice["message"];
    if !msg["refusal"].is_null() {
        return Err(REFUSED);
    }
    if !msg["role"].is_null() && msg["role"] != "assistant" {
        return Err(INVALID);
    }
    let text = msg["content"].as_str().ok_or(INVALID)?.to_owned();
    if text.trim().is_empty() {
        Err(INVALID)
    } else {
        Ok(text)
    }
}

#[derive(Default)]
struct Stream {
    usage: InputUsage,
    buffer: Vec<u8>,
    text: String,
    done: bool,
    bytes: usize,
}
impl Stream {
    fn feed(&mut self, chunk: &[u8]) -> Result<()> {
        if chunk.len() > MAX_STREAM_BYTES - self.bytes {
            return Err("Provider stream exceeds 64 MiB including metadata.");
        }
        self.bytes += chunk.len();
        for &b in chunk {
            if b != b'\n' {
                if self.buffer.len() == MAX {
                    return Err("Provider stream line exceeds 1 MiB.");
                }
                self.buffer.push(b);
                continue;
            }
            let line = std::str::from_utf8(&self.buffer)
                .map_err(|_| INVALID)?
                .trim();
            if let Some(value) = line.strip_prefix("data:").map(str::trim) {
                if value == "[DONE]" {
                    self.done = true;
                    break;
                }
                let event: Value = serde_json::from_str(value).map_err(|_| INVALID)?;
                if !event["error"].is_null() {
                    return Err(INVALID);
                }
                if event["usage"].is_object() {
                    self.usage = InputUsage::chat(&event["usage"]);
                }
                let choice = &event["choices"][0];
                finish(&choice["finish_reason"])?;
                let delta = &choice["delta"];
                if !delta["role"].is_null() && delta["role"] != "assistant" {
                    return Err(INVALID);
                }
                if !delta["refusal"].is_null() {
                    return Err(REFUSED);
                }
                let part = delta["content"].as_str();
                if let Some(part) = part {
                    if self.text.len() + part.len() > MAX {
                        return Err("Decoded reply exceeds 1 MiB.");
                    }
                    self.text.push_str(part);
                }
            }
            self.buffer.clear();
        }
        Ok(())
    }
}

async fn send(
    m: &ApiModelConfig,
    key: Option<&str>,
    system: &str,
    prompt: Prompt<'_>,
    mut update: impl FnMut(&str),
    usage: &UsageLog,
) -> Result<String> {
    if m.protocol == Protocol::BedrockConverse {
        #[cfg(feature = "bedrock")]
        return super::bedrock::send(m, system, prompt, update, usage).await;
        #[cfg(not(feature = "bedrock"))]
        return Err("This build does not include Bedrock support.");
    }
    let req = client()?
        .post(format!("{}/chat/completions", m.api_root))
        .json(&payload(m, system, prompt));
    let mut response = checked(authorize(key, req)).await?;
    if !m.stream {
        let body = json_body(response).await?;
        usage.record(InputUsage::chat(&body["usage"]));
        return answer(&body);
    }
    let mut stream = Stream::default();
    while let Some(chunk) = response.chunk().await.map_err(|e| network(&e))? {
        let previous = stream.text.len();
        stream.feed(&chunk)?;
        if stream.text.len() > previous {
            update(&stream.text[previous..]);
        }
        if stream.done && !stream.text.trim().is_empty() {
            usage.record(stream.usage);
            return Ok(stream.text);
        }
    }
    Err("Stream ended before the provider confirmed completion.")
}

/// List HTTP model IDs without sending prompts or source.
///
/// # Errors
/// Reject an invalid root, missing credentials or an unusable provider reply.
pub fn discover(
    mut target: ApiModelConfig,
    session_key: Option<String>,
    cancel: &AtomicBool,
) -> Result<Vec<String>> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled");
    }
    // Discovery precedes model selection. Validate only the connection fields.
    target.display_name = "Discovery".into();
    target.provider_model_id = "Discovery".into();
    target.validate()?;
    if target.protocol == Protocol::BedrockConverse {
        return Err("Enter the Bedrock model ID manually.");
    }
    let key = target.key(session_key)?;
    run(cancel, list(&target, key.as_deref()))
}

async fn list(m: &ApiModelConfig, key: Option<&str>) -> Result<Vec<String>> {
    let req = client()?.get(format!("{}/models", m.api_root));
    let data = json_body(checked(authorize(key, req)).await?).await?;
    let mut ids = data["data"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .filter_map(|row| row["id"].as_str())
        .filter(|id| !id.is_empty() && id.len() <= 512 && !id.chars().any(char::is_control))
        .take(500)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    ids.sort();
    if ids.is_empty() {
        return Err("No models reported. Enter the provider model ID manually.");
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::{Stream, answer, json, run};
    use std::sync::atomic::AtomicBool;

    #[test]
    fn a_cancelled_task_is_never_polled() {
        let result = run(&AtomicBool::new(true), async { Ok(()) });
        assert_eq!(result, Err("Cancelled"));
    }
    #[test]
    fn stream_overhead_does_not_cut_off_a_short_answer() {
        let mut stream = Stream::default();
        let frame = concat!(
            r#"data: {"id":"chatcmpl-local","object":"chat.completion.chunk","model":"qwen2.5:0.5b","#,
            r#""choices":[{"index":0,"delta":{"content":"λ"},"finish_reason":null}]}"#,
            "\n\n"
        );
        for _ in 0..8_192 {
            stream.feed(frame.as_bytes()).unwrap();
        }
        stream.feed(b"data: [DONE]\n").unwrap();
        assert!(stream.done);
        assert_eq!(stream.text, "λ".repeat(8_192));
    }

    #[test]
    fn stream_counts_metadata_across_chunks_even_without_text() {
        let heartbeat = b": ping\n";
        let mut stream = Stream {
            bytes: super::MAX_STREAM_BYTES - heartbeat.len(),
            ..Stream::default()
        };
        stream.feed(heartbeat).unwrap();
        assert!(stream.feed(b"\n").is_err());
    }

    #[test]
    fn stream_rejects_an_unterminated_line_across_chunks() {
        let mut stream = Stream::default();
        stream.feed(&vec![b'x'; super::MAX]).unwrap();
        assert!(stream.feed(b"x").is_err());
    }

    #[test]
    fn stream_limits_decoded_text_across_events() {
        let mut stream = Stream::default();
        let part = "λ".repeat(32 * 1024);
        let event = json!({"choices":[{"delta":{"content":part}}]});
        let frame = format!("data: {event}\n");
        for _ in 0..16 {
            stream.feed(frame.as_bytes()).unwrap();
        }
        assert!(stream.feed(frame.as_bytes()).is_err());
        assert_eq!(stream.text, part.repeat(16));
    }

    #[test]
    fn split_stream_frames_do_not_corrupt_unicode_or_accept_refusals() {
        let mut stream = Stream::default();
        for byte in
            "data: {\"choices\":[{\"delta\":{\"content\":\"λ\"}}]}\r\n\r\ndata: [DONE]\n".bytes()
        {
            stream.feed(&[byte]).unwrap();
        }
        assert_eq!(stream.text, "λ");
        assert!(stream.done);
        let reply = json!({"choices":[{"message":{"role":"user","content":"untrusted"}}]});
        assert!(answer(&reply).is_err());
        let msg = json!({"choices":[{"message":{"role":"assistant","refusal":"denied","content":"partial"}}]});
        assert!(answer(&msg).is_err());
    }
}

#[cfg(test)]
mod request_tests {
    use super::{ApiModelConfig, Protocol, payload};
    #[test]
    fn raw_messages_preserve_whitespace_and_never_include_credentials() {
        for protocol in [Protocol::ChatCompletions, Protocol::BedrockConverse] {
            let target = ApiModelConfig {
                protocol,
                credential_id: Some("private-id".into()),
                ..ApiModelConfig::default()
            };
            let body = payload(&target, "", "  hello\n".into());
            assert!(body.get("system").is_none());
            assert_eq!(body["messages"].as_array().unwrap().len(), 1);
            let content = &body["messages"][0]["content"];
            assert_eq!(
                if protocol == Protocol::BedrockConverse {
                    &content[0]["text"]
                } else {
                    content
                },
                "  hello\n"
            );
            assert!(!body.to_string().contains("private-id"));
            assert!(
                payload(&target, "custom instruction", "hello".into())
                    .to_string()
                    .contains("custom instruction")
            );
        }
    }
}

#[test]
fn ordinary_prompt_does_not_seed_the_placeholder_graph() {
    assert!(
        !SYSTEM.contains("A[Read] --> B[Check]"),
        "The model echoed this sample when asked to annotate a script"
    );
}
