//! Worker-side Ask AI interfaces. Callers handle user input and history.
#[cfg(feature = "bedrock")]
mod bedrock;
pub mod codex;
pub mod connection;
mod models;
pub mod openrouter;
// Select the native CLI implementation once. Discovery, approval and launch
// share the same checks and ordering on every supported target.
#[cfg_attr(unix, path = "platform/unix.rs")]
#[cfg_attr(windows, path = "platform/windows.rs")]
#[cfg_attr(not(any(unix, windows)), path = "platform/unsupported.rs")]
mod platform;
pub mod provider;

pub mod explore;
pub mod grok;
pub mod installation;
pub mod worker;
use std::sync::atomic::{AtomicBool, Ordering};

/// One worker invocation. Only pass confirmed content to a live backend.
pub trait Backend {
    /// Run once, reporting incremental text and returning the complete answer.
    /// Implementations must cooperate with cancellation during blocking work.
    ///
    /// # Errors
    /// Return static, display-safe guidance on cancellation or failure.
    fn answer(
        self,
        prompt: &str,
        cancel: &AtomicBool,
        update: impl FnMut(&str),
    ) -> Result<String, &'static str>;
}

/// CLI provider selected in Ask AI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum CliProvider {
    /// Codex App Server.
    Codex,
    /// Grok Build over ACP.
    #[serde(rename = "grok")]
    GrokBuild,
}

/// Only a positively verified subscription can receive a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Billing {
    /// Eligible subscription with API fallback disabled.
    Subscription,
    /// Usage billed to an API key.
    ApiKey,
    /// The CLI could not establish how usage will be billed.
    Unknown,
}

/// Identity bound to a selected model. Never store CLI credentials here.
#[derive(PartialEq, Eq)]
pub struct CliModelChoice {
    /// Expected CLI provider.
    pub provider: CliProvider,
    /// Opaque account identity, independent of display name.
    pub account: String,
    /// Exact provider model ID.
    pub model: String,
}

/// Fresh discovery result from the session that will perform the turn.
#[derive(Clone)]
pub struct Capabilities {
    /// Active provider.
    pub provider: CliProvider,
    /// Signed-in identity.
    pub account: String,
    /// Verified billing mode.
    pub billing: Billing,
    /// Models currently available to this account.
    pub models: Vec<String>,
}

/// A single request issued after session checks. Only the dispatcher can construct it.
///
/// ```compile_fail
/// use reviewable_ai::VerifiedTurn;
/// let turn = VerifiedTurn { model: "unchecked", prompt: "source" };
/// ```
pub struct VerifiedTurn<'a> {
    model: &'a str,
    prompt: &'a str,
}

impl VerifiedTurn<'_> {
    /// Exact model approved for this session.
    #[must_use]
    pub fn model(&self) -> &str {
        self.model
    }

    /// Confirmed input for this attempt.
    #[must_use]
    pub fn prompt(&self) -> &str {
        self.prompt
    }
}

impl std::fmt::Debug for VerifiedTurn<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VerifiedTurn").finish_non_exhaustive()
    }
}

/// A single CLI session. Discovery has no access to the prompt.
pub trait CliSession {
    /// Recheck identity and access without sending repository content.
    ///
    /// # Errors
    /// Fail closed on unsupported versions, routing or authentication errors.
    fn discover(&mut self, cancel: &AtomicBool) -> Result<Capabilities, &'static str>;

    /// Use the same session and exact model, without automatic fallback.
    ///
    /// # Errors
    /// Return safe guidance if interrupted or unable to finish.
    fn turn(
        self,
        request: VerifiedTurn<'_>,
        cancel: &AtomicBool,
        update: impl FnMut(&str),
    ) -> Result<String, &'static str>;
}

/// Bind a freshly confirmed choice to one session for a single attempt.
pub fn cli_backend(choice: &CliModelChoice, session: impl CliSession) -> impl Backend {
    CliBackend { choice, session }
}

struct CliBackend<'a, S> {
    choice: &'a CliModelChoice,
    session: S,
}

impl<S: CliSession> Backend for CliBackend<'_, S> {
    fn answer(
        mut self,
        prompt: &str,
        cancel: &AtomicBool,
        update: impl FnMut(&str),
    ) -> Result<String, &'static str> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        let current = self.session.discover(cancel)?;
        if current.billing != Billing::Subscription {
            return Err("Subscription billing could not be verified.");
        }
        if self.choice.account.trim().is_empty()
            || current.provider != self.choice.provider
            || current.account != self.choice.account
        {
            return Err("CLI provider or account changed. Reconnect and review the request.");
        }
        if self.choice.model.trim().is_empty() || !current.models.contains(&self.choice.model) {
            return Err("Model unavailable. Select a model again.");
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        let request = VerifiedTurn {
            model: &self.choice.model,
            prompt,
        };
        let mut update = update;
        let result = self.session.turn(request, cancel, |chunk| {
            if !cancel.load(Ordering::Relaxed) {
                update(chunk);
            }
        });
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        result
    }
}

impl std::fmt::Debug for CliModelChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CliModelChoice")
            .field("provider", &self.provider)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Capabilities {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Capabilities")
            .field("provider", &self.provider)
            .field("billing", &self.billing)
            .finish_non_exhaustive()
    }
}

/// Offline default. No account, credentials or network required.
#[derive(Debug)]
pub struct Simulation;
impl Backend for Simulation {
    fn answer(
        self,
        question: &str,
        cancel: &AtomicBool,
        _update: impl FnMut(&str),
    ) -> Result<String, &'static str> {
        for _ in 0..24 {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled");
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        let q = question.to_lowercase();
        if q.trim() == "/fail" {
            return Err("Simulation failed.");
        }
        let answer = if q.contains("diagram") || q.contains("flow") {
            "**Example lookup flow**\n\n```mermaid\nflowchart LR\n A[Lookup] --> B{Hit?}\n B -->|Yes| C[Return]\n B -->|No| D[Parse]\n D --> C\n```"
        } else if q.contains("code") || q.contains("example") {
            "**Example** · A cache hit can return early.\n\n```rust\nif let Some(tree) = cache.get(&id) {\n    return tree.clone();\n}\n```"
        } else {
            "**Simulated review** · Check what happens on a cache miss. A test with two lookups for the same key can verify that the second call reuses the first result."
        };
        Ok(answer.to_owned())
    }
}
