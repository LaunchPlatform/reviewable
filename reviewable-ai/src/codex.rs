//! Codex App Server v2. One isolated process owns sign-in, discovery and independent ephemeral turns.
//! Wire fields follow the schemas from codex-cli 0.172.0-alpha.2 and 0.180.0.
pub(crate) mod trace;
use crate::{Billing, Capabilities, CliProvider, CliSession, VerifiedTurn, worker::Process};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
pub use trace::set_trace_sink;

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "Unexpected Codex protocol response.";
const LOGIN: &str = "Codex could not start browser sign-in (account/login/start). Close other pending Codex logins and retry.";
const ACCOUNT: &str =
    "Codex could not verify the signed-in user (account/read). Retry the request.";
const LIMITS: &str = "Codex could not verify subscription usage (account/rateLimits/read). Check connectivity and retry.";
const MODELS: &str =
    "Codex returned no usable model list (model/list). Check account access and retry.";
const INIT: &str = "Codex did not return a compatible App Server handshake (initialize).";
const AUTH: &str = "Sign in to an eligible ChatGPT subscription in Codex.";
const QUOTA: &str = "Included ChatGPT usage is unavailable. Check the account and quota.";
const SCOPE: &str = "Codex changed the model, provider or tool policy. Request stopped.";
const CHANGED: &str = "Codex account changed. Review the destination again.";
const MAX: usize = 1024 * 1024;

// Map only our own request names. Never expose CLI messages, callback URLs or account data.
fn step_error(method: &str) -> &'static str {
    match method {
        "initialize" => INIT,
        "account/login/start" => LOGIN,
        "account/read" => ACCOUNT,
        "account/rateLimits/read" => LIMITS,
        "model/list" => MODELS,
        "thread/start" => "Codex could not start a read-only thread (thread/start).",
        _ => INVALID,
    }
}

trait Wire {
    fn cwd(&self) -> Result<&str>;
    fn send(&mut self, message: &Value, cancel: &AtomicBool) -> Result<()>;
    fn read(&mut self, cancel: &AtomicBool) -> Result<Value>;
    fn interrupt(&mut self, message: &Value);
    fn verified(&self) -> bool;
}
impl Wire for Process {
    fn cwd(&self) -> Result<&str> {
        self.directory().to_str().ok_or(SCOPE)
    }
    fn send(&mut self, message: &Value, cancel: &AtomicBool) -> Result<()> {
        Self::send(self, message, cancel)
    }
    fn read(&mut self, cancel: &AtomicBool) -> Result<Value> {
        self.receive(cancel)
    }
    fn interrupt(&mut self, message: &Value) {
        Self::interrupt(self, message);
    }
    fn verified(&self) -> bool {
        self.authenticated
    }
}

struct Client<W> {
    wire: W,
    trace: trace::Trace,
    completed: Option<(String, String)>,
    usage: crate::provider::InputUsage,
    next: u64,
    initialized: bool,
    version: Option<String>,
    awaiting_initial_identity: bool,
    used: Option<u8>,
    observed: Option<String>,
    rejection: Option<i64>,
    efforts: crate::connection::Efforts,
    effort: Option<String>,
}

/// A connected Codex process. Use only on its synchronous owner thread.
#[derive(Debug)]
pub struct Codex(Client<Process>);

impl<W> std::fmt::Debug for Client<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client").finish_non_exhaustive()
    }
}
impl Codex {
    /// Attach a trusted worker with a caller-observed version for consistency checks.
    ///
    /// # Errors
    /// Rejects other providers and empty version identifiers.
    pub fn connect(process: Process, version: &str) -> Result<Self> {
        if process.provider() != CliProvider::Codex {
            return Err(INVALID);
        }
        let mut client = Client::new(process);
        if version.trim().is_empty() {
            return Err(INIT);
        }
        client.version = Some(version.to_owned());
        Ok(Self(client))
    }

    /// Negotiate with the running App Server before offering browser login.
    ///
    /// # Errors
    /// Rejects malformed initialization and unexpected configuration homes.
    pub fn probe(process: Process, cancel: &AtomicBool) -> Result<Self> {
        if process.provider() != CliProvider::Codex {
            return Err(INVALID);
        }
        let mut client = Client::new(process);
        client.probe(cancel)?;
        Ok(Self(client))
    }

    pub(crate) fn version(&self) -> Option<&str> {
        self.0.version.as_deref()
    }

    /// Run explicit browser sign-in. The callback receives a temporary URL, never a token file.
    ///
    /// # Errors
    /// Rejects non-OpenAI URLs, stale login IDs and unsuccessful attempts.
    pub fn login(
        &mut self,
        cancel: &AtomicBool,
        open: impl FnOnce(&str) -> Result<()>,
    ) -> Result<()> {
        self.0.wire.authenticated = false;
        self.0.login(cancel, open)?;
        self.0.wire.authenticated = true;
        Ok(())
    }

    pub(crate) fn home(&self) -> &std::path::Path {
        self.0.wire.directory()
    }

    pub(crate) fn observed_account(&self) -> Option<&str> {
        self.0.observed.as_deref()
    }

    pub(crate) fn resume(&mut self, expected: &str, cancel: &AtomicBool) -> Result<Capabilities> {
        self.0.awaiting_initial_identity = true;
        let mut caps = self.0.discover(cancel)?;
        if caps.account != expected {
            return Err("Codex returned a different user or workspace than the saved login.");
        }
        self.0.wire.authenticated = true;
        caps.billing = Billing::Subscription;
        Ok(caps)
    }

    pub(crate) fn usage(&self) -> crate::provider::InputUsage {
        self.0.usage
    }

    pub(crate) fn take_rejection(&mut self) -> Option<i64> {
        self.0.rejection.take()
    }

    pub(crate) fn efforts(&self) -> &crate::connection::Efforts {
        &self.0.efforts
    }

    pub(crate) fn refresh(&mut self, cancel: &AtomicBool) -> Result<Capabilities> {
        self.0.wire.begin_turn();
        self.0.discover(cancel)
    }

    pub(crate) fn answer(
        &mut self,
        choice: &crate::CliModelChoice,
        effort: Option<String>,
        prompt: &str,
        cancel: &AtomicBool,
        update: impl FnMut(&str),
    ) -> Result<String> {
        use crate::Backend;
        self.0.usage = crate::provider::InputUsage::default();
        self.0.rejection = None;
        self.0.effort = effort;
        self.0.wire.begin_turn();
        crate::cli_backend(choice, &mut self.0).answer(prompt, cancel, update)
    }

    /// Percentage consumed in the primary included usage window after discovery.
    #[must_use]
    pub fn used_percent(&self) -> Option<u8> {
        self.0.used
    }
}

impl CliSession for Codex {
    fn discover(&mut self, cancel: &AtomicBool) -> Result<Capabilities> {
        self.0.discover(cancel)
    }
    fn turn(
        self,
        request: VerifiedTurn<'_>,
        cancel: &AtomicBool,
        update: impl FnMut(&str),
    ) -> Result<String> {
        self.0.turn(request, cancel, update)
    }
}

fn field(v: &Value, key: &str) -> Result<String> {
    v[key]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or(INVALID)
}

// App Server v2 McpServerStatusUpdatedNotification reports server startup only.
// The thread emitter supplies threadId even though the shared schema permits null.
// Never interpret server names, diagnostic text or startup success as authority.
fn mcp_startup_progress(params: &Value) -> bool {
    params["name"]
        .as_str()
        .is_some_and(|name| !name.trim().is_empty())
        && matches!(
            params["status"].as_str(),
            Some("starting" | "ready" | "failed" | "cancelled")
        )
        && params.get("turnId").is_none()
        && (params["durationMs"].is_null() || params["durationMs"].is_u64())
        && (params["environmentId"].is_null() || params["environmentId"].is_string())
        && (params["error"].is_null() || params["error"].is_string())
        && (params["failureReason"].is_null()
            || params["failureReason"] == "reauthenticationRequired")
}

fn check_started(turn: &Value) -> Result<()> {
    if turn
        .get("status")
        .is_some_and(|status| status != "inProgress")
        || !turn["error"].is_null()
    {
        return Err("Codex turn/start reported a failed or inactive turn.");
    }
    Ok(())
}

// These two advisories do not enable tools or change the chosen model.
// Never log the CLI's text (it may contain a local path).
fn text_only_advisory(params: &Value, thread: &str, model: &str) -> bool {
    if params["threadId"] != thread {
        return false;
    }
    let Some(message) = params["message"].as_str() else {
        return false;
    };
    message == format!("Model metadata for `{model}` not found. Defaulting to fallback metadata; this can degrade performance and cause issues.")
        || message.strip_prefix("Code Mode is unavailable because failed to spawn code-mode host ")
            .and_then(|rest| rest.strip_suffix(": host executable was not found. Code mode will fail closed; enable `features.code_mode_host` and install `codex-code-mode-host`."))
            .is_some_and(|path| path.ends_with("/codex-code-mode-host") && !path.chars().any(char::is_control))
}

impl<W: Wire> Client<W> {
    fn new(wire: W) -> Self {
        Self {
            wire,
            trace: trace::Trace::new(),
            completed: None,
            usage: crate::provider::InputUsage::default(),
            next: 0,
            initialized: false,
            version: None,
            awaiting_initial_identity: false,
            used: None,
            observed: None,
            rejection: None,
            efforts: std::collections::HashMap::new(),
            effort: None,
        }
    }
    fn read(
        &mut self,
        cancel: &AtomicBool,
        thread: Option<&str>,
        turn: Option<&str>,
    ) -> Result<(Value, trace::Dispatch)> {
        loop {
            let event = self.wire.read(cancel)?;
            // Startup can span RPC boundaries or finish after the answer. Only
            // recognize the announced/active thread and the last completed one.
            if event.get("id").is_none() && event["method"] == "mcpServer/startupStatus/updated" {
                let p = &event["params"];
                let scope = thread.filter(|id| p["threadId"] == *id).or_else(|| {
                    self.completed
                        .as_ref()
                        .map(|(id, _)| id.as_str())
                        .filter(|id| p["threadId"] == *id)
                });
                let dispatch = self
                    .trace
                    .receive(&event, self.next, scope.or(thread), None);
                if scope.is_none() || !mcp_startup_progress(p) {
                    trace::event(if scope.is_none() {
                        "invalid mcp_thread"
                    } else {
                        "invalid mcp_progress"
                    });
                    return Err(INVALID);
                }
                dispatch.ignore();
                continue;
            }
            // A usage summary can be queued behind completion and surface
            // during the next discovery. It never replaces a quota check.
            if event.get("id").is_none()
                && event["method"] == "thread/tokenUsage/updated"
                && let Some((previous_thread, previous_turn)) = &self.completed
                && event["params"]["threadId"] == *previous_thread
                && event["params"]["turnId"] == *previous_turn
            {
                self.trace
                    .receive(
                        &event,
                        self.next,
                        Some(previous_thread),
                        Some(previous_turn),
                    )
                    .ignore();
                continue;
            }
            let dispatch = self.trace.receive(&event, self.next, thread, turn);
            if event.get("id").is_some() && event.get("method").is_some() {
                return Err("Codex sent an unexpected server request.");
            }
            if event["method"] == "remoteControl/status/changed" && event.get("id").is_none() {
                if event["params"]["status"] == "disabled" {
                    dispatch.ignore();
                    continue;
                }
                return Err("Disable Codex remote control before connecting.");
            }
            if event["method"] == "configWarning" {
                if event["params"]["summary"]
                    == "Codex's Linux sandbox uses bubblewrap and needs access to create user namespaces."
                {
                    return Err(
                        "Codex needs Linux user namespaces for its sandbox. Check your bubblewrap setup.",
                    );
                }
                return Err(
                    "Codex reported a configuration warning (configWarning). Check the CLI configuration and sandbox setup.",
                );
            }
            // A global skill list invalidation has no thread or turn. It
            // carries no instructions and never satisfies a pending RPC.
            if event.get("id").is_none() && event["method"] == "skills/changed" {
                dispatch.ignore();
                continue;
            }
            // App catalog updates do not change the account, model or execution policy.
            if event.get("id").is_none()
                && event["method"] == "app/list/updated"
                && event["params"]["data"].is_array()
            {
                dispatch.ignore();
                continue;
            }
            return Ok((event, dispatch));
        }
    }

    // Announcements can race either RPC. Check the same destination fields
    // regardless of which copy of the thread arrives first.
    fn checked_thread(&self, thread: &Value, model: &str) -> Result<String> {
        if thread["cwd"] != self.wire.cwd()?
            || thread["modelProvider"] != "openai"
            || thread["ephemeral"] != true
            || self
                .version
                .as_deref()
                .is_some_and(|v| thread["cliVersion"] != v)
            || (!thread["model"].is_null() && thread["model"] != model)
        {
            return Err(SCOPE);
        }
        field(thread, "id").inspect_err(|_| trace::event("invalid thread_id"))
    }

    fn call(&mut self, method: &'static str, params: &Value, cancel: &AtomicBool) -> Result<Value> {
        // Browser login and restored sessions can both announce the account on startup.
        // Only the immediately following read establishes the initial identity.
        let mut announced = None;
        let initial =
            std::mem::take(&mut self.awaiting_initial_identity) && method == "account/read";
        self.next += 1;
        self.trace.send(method);
        self.wire.send(
            &json!({"id":self.next,"method":method,"params":params}),
            cancel,
        )?;
        loop {
            let (msg, dispatch) = self.read(cancel, announced.as_deref(), None)?;
            if msg.get("id").is_some() {
                if msg["id"] != self.next || msg.get("error").is_some() {
                    return Err(step_error(method));
                }
                let result = msg
                    .get("result")
                    .filter(|v| v.is_object())
                    .cloned()
                    .ok_or_else(|| step_error(method))?;
                if announced.is_some_and(|id: String| result["thread"]["id"] != id) {
                    return Err(SCOPE);
                }
                dispatch.accept();
                return Ok(result);
            }
            match msg["method"].as_str() {
                Some("account/updated" | "account/rateLimits/updated") if initial => (),
                Some("account/updated") => return Err(CHANGED),

                Some("thread/started") if method == "thread/start" && announced.is_none() => {
                    announced = Some(self.checked_thread(
                        &msg["params"]["thread"],
                        params["model"].as_str().ok_or(INVALID)?,
                    )?);
                }
                Some("thread/status/changed") => (),
                Some("account/rateLimits/updated") => return Err(QUOTA),
                _ => return Err(step_error(method)),
            }
            dispatch.ignore();
        }
    }
    fn handshake(&mut self, cancel: &AtomicBool) -> Result<Value> {
        let info = self.call(
            "initialize",
            &json!({"clientInfo":{"name":"reviewable","version":env!("CARGO_PKG_VERSION")}}),
            cancel,
        )?;
        self.trace.send("initialized");
        self.wire.send(&json!({"method":"initialized"}), cancel)?;
        Ok(info)
    }

    fn probe(&mut self, cancel: &AtomicBool) -> Result<()> {
        let info = self.handshake(cancel)?;
        let user_agent = field(&info, "userAgent").map_err(|_| INIT)?;
        // The version is diagnostic. Compatible servers can change the user-agent
        // format, and a CLI upgrade between launches needs no app update.
        let reported = user_agent
            .split_ascii_whitespace()
            .next()
            .and_then(|s| s.strip_prefix("reviewable/"));
        if reported == Some("") {
            return Err(INIT);
        }
        if self
            .version
            .as_deref()
            .zip(reported)
            .is_some_and(|(expected, actual)| expected != actual)
        {
            return Err("Codex changed during startup. Test the protocol again.");
        }
        if info["codexHome"] != self.wire.cwd()? {
            return Err("Codex did not use the isolated configuration directory.");
        }
        if let Some(version) = reported {
            self.version = Some(version.to_owned());
        }
        self.initialized = true;
        Ok(())
    }

    fn init(&mut self, cancel: &AtomicBool) -> Result<()> {
        if !self.initialized {
            self.probe(cancel)?;
        }
        Ok(())
    }
    fn login(&mut self, cancel: &AtomicBool, open: impl FnOnce(&str) -> Result<()>) -> Result<()> {
        self.init(cancel)?;
        let reply = self.call("account/login/start", &json!({"type":"chatgpt"}), cancel)?;
        let id = field(&reply, "loginId").map_err(|_| LOGIN)?;
        let raw = reply["authUrl"].as_str().ok_or(LOGIN)?;
        let url = url::Url::parse(raw).map_err(|_| LOGIN)?;
        if reply["type"] != "chatgpt"
            || url.scheme() != "https"
            || url.host_str() != Some("auth.openai.com")
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/oauth/authorize"
        {
            return Err("Codex returned an untrusted sign-in destination. Browser login stopped.");
        }
        let result = open(url.as_str()).and_then(|()| {
            loop {
                let (event,dispatch) = self.read(cancel,None,None)?;
                match event["method"].as_str() {
                    Some("account/login/completed")
                        if event["params"]["loginId"] == id
                            && event["params"]["success"] == true =>
                    {
                        dispatch.accept(); self.awaiting_initial_identity = true;
                        break Ok(());
                    }
                    Some("account/updated" | "account/rateLimits/updated") => dispatch.ignore(),
                    _ => break Err("Codex did not confirm this browser login (account/login/completed). Retry sign-in."),
                }
            }
        });
        if result.is_err() {
            self.next += 1;
            self.trace.send("account/login/cancel");
            self.wire.interrupt(
                &json!({"id":self.next,"method":"account/login/cancel","params":{"loginId":id}}),
            );
        }
        result
    }
    fn identity(&mut self, cancel: &AtomicBool) -> Result<String> {
        let account = self.call("account/read", &json!({"refreshToken":false}), cancel)?;
        let plan = &account["account"]["planType"];
        if account["account"]["type"] != "chatgpt"
            || !matches!(
                plan.as_str(),
                Some("plus" | "pro" | "team" | "business" | "enterprise" | "edu")
            )
        {
            return Err(AUTH);
        }
        let user = field(&account, "userId").map_err(|_| ACCOUNT)?;
        let quota = self.call("account/rateLimits/read", &json!({}), cancel)?;
        let identity = json!([user, field(&quota, "accountId").map_err(|_| LIMITS)?]).to_string();
        self.observed = Some(identity.clone());
        let limits = &quota["rateLimits"];
        let percentage = limits["primary"]["usedPercent"]
            .as_u64()
            .filter(|v| *v < 100)
            .ok_or(QUOTA)?;
        if quota["ordinaryUsageAllowed"] != true
            || limits["credits"]["hasCredits"] == true
            || limits["credits"]["unlimited"] == true
            || limits["planType"] != *plan
            || !limits["rateLimitReachedType"].is_null()
            || limits["spendControlReached"] != false
            || (!limits["secondary"].is_null()
                && limits["secondary"]["usedPercent"]
                    .as_u64()
                    .is_none_or(|v| v >= 100))
        {
            return Err(QUOTA);
        }
        self.used = u8::try_from(percentage).ok();
        Ok(identity)
    }

    // App Server may announce the turn before acknowledging its RPC. A
    // notification alone never authorizes streaming or resending the prompt.
    fn start_turn(
        &mut self,
        thread: &str,
        model: &str,
        params: &Value,
        cancel: &AtomicBool,
    ) -> Result<String> {
        const MISMATCH: &str = "Codex turn/start rejected a mismatched turn/started.";
        const MALFORMED: &str = "Codex turn/start received a malformed result.";
        self.next += 1;
        self.trace.send("turn/start");
        self.wire.send(
            &json!({"id":self.next,"method":"turn/start","params":params}),
            cancel,
        )?;
        let mut announced = None;
        loop {
            let (msg, dispatch) = self.read(cancel, Some(thread), announced.as_deref())?;
            if let Some(id) = msg.get("id") {
                if *id != self.next {
                    return Err("Codex turn/start received a mismatched response ID.");
                }
                if let Some(error) = msg.get("error") {
                    if announced.is_some() || msg.get("result").is_some() {
                        return Err("Codex turn/start received a contradictory error response.");
                    }
                    if error["message"].is_string() {
                        self.rejection = error["code"].as_i64();
                    }
                    return Err("Codex turn/start returned an RPC error.");
                }
                check_started(&msg["result"]["turn"])?;
                let turn = field(&msg["result"]["turn"], "id").map_err(|_| MALFORMED)?;
                if announced.is_some_and(|id| id != turn) {
                    return Err(MISMATCH);
                }
                dispatch.accept();
                return Ok(turn);
            }
            let p = &msg["params"];
            match msg["method"].as_str() {
                Some("turn/started") => {
                    if p["threadId"] != thread || announced.is_some() {
                        return Err(MISMATCH);
                    }
                    check_started(&p["turn"])?;
                    announced = Some(field(&p["turn"], "id").map_err(|_| MISMATCH)?);
                    dispatch.accept();
                    continue;
                }
                Some("thread/started") if self.checked_thread(&p["thread"], model)? == thread => (),
                Some("thread/status/changed") if p["threadId"] == thread => (),
                Some("warning") if text_only_advisory(p, thread, model) => (),
                Some("account/updated") => return Err(CHANGED),
                Some("account/rateLimits/updated") => return Err(QUOTA),
                Some("warning") => return Err("Codex turn/start received an unexpected warning."),
                Some("item/started") => {
                    return Err("Codex turn/start received unexpected item/started.");
                }
                Some("thread/started") => {
                    return Err("Codex turn/start received unexpected thread/started.");
                }
                Some("thread/status/changed") => {
                    return Err("Codex turn/start received unexpected thread/status/changed.");
                }
                Some("turn/completed") => {
                    return Err("Codex turn/start received unexpected turn/completed.");
                }
                Some("model/rerouted") => {
                    return Err("Codex turn/start received unexpected model/rerouted.");
                }
                Some("thread/settings/updated") => {
                    return Err("Codex turn/start received unexpected thread/settings/updated.");
                }
                Some("error") => return Err("Codex turn/start received an error notification."),
                _ => return Err("Codex turn/start received an unknown notification."),
            }
            dispatch.ignore();
        }
    }

    fn stream(
        &mut self,
        thread: &str,
        turn: &str,
        model: &str,
        cancel: &AtomicBool,
        mut update: impl FnMut(&str),
    ) -> Result<String> {
        let mut answer = String::new();
        loop {
            let (event, dispatch) = self.read(cancel, Some(thread), Some(turn))?;
            if event.get("id").is_some() {
                return Err(SCOPE);
            }
            let p = &event["params"];
            let method = event["method"].as_str().ok_or(INVALID)?;
            if method == "account/updated" {
                return Err(CHANGED);
            }
            if method == "account/rateLimits/updated"
                || (method == "thread/status/changed" && p["threadId"] == thread)
                || (method == "thread/started"
                    && self.checked_thread(&p["thread"], model)? == thread)
            {
                dispatch.ignore();
                continue;
            }
            if p["threadId"] != thread {
                trace::event(if p["threadId"].is_string() {
                    "invalid stream_thread_mismatch"
                } else {
                    "invalid stream_thread_missing"
                });
                return Err(INVALID);
            }
            match method {
                "warning" if text_only_advisory(p, thread, model) => (),
                "turn/started" if p["turn"]["id"] == turn => check_started(&p["turn"])?,
                "turn/completed"
                    if p["turn"]["id"] == turn
                        && p["turn"]["status"] == "completed"
                        && p["turn"]["error"].is_null()
                        && !answer.trim().is_empty() =>
                {
                    self.completed = Some((thread.to_owned(), turn.to_owned()));
                    dispatch.accept();
                    return Ok(answer);
                }
                "item/agentMessage/delta" if p["turnId"] == turn => {
                    let text = p["delta"].as_str().ok_or_else(|| {
                        trace::event("invalid stream_delta");
                        INVALID
                    })?;
                    if text.len() + answer.len() > MAX {
                        return Err("Codex answer too large.");
                    }
                    answer.push_str(text);
                    update(text);
                    dispatch.accept();
                    continue;
                }
                "item/started" | "item/completed"
                    if p["turnId"] == turn
                        && matches!(
                            p["item"]["type"].as_str(),
                            Some("userMessage" | "agentMessage" | "reasoning")
                        ) => {}
                "item/reasoning/summaryTextDelta"
                | "item/reasoning/summaryPartAdded"
                | "item/reasoning/textDelta"
                    if p["turnId"] == turn => {}
                "thread/tokenUsage/updated" if p["turnId"] == turn => {
                    let last = &p["tokenUsage"]["last"];
                    self.usage = crate::provider::InputUsage {
                        input: last["inputTokens"].as_u64(),
                        cached: last["cachedInputTokens"].as_u64(),
                    };
                }
                _ => return Err(SCOPE),
            }
            dispatch.ignore();
        }
    }
}

impl<W: Wire> CliSession for Client<W> {
    fn discover(&mut self, cancel: &AtomicBool) -> Result<Capabilities> {
        self.current(cancel)
    }
    fn turn(
        mut self,
        request: VerifiedTurn<'_>,
        cancel: &AtomicBool,
        update: impl FnMut(&str),
    ) -> Result<String> {
        (&mut self).turn(request, cancel, update)
    }
}

impl<W: Wire> Client<W> {
    fn current(&mut self, cancel: &AtomicBool) -> Result<Capabilities> {
        self.observed = None;
        self.used = None;
        self.init(cancel)?;
        let account = self.identity(cancel)?;
        let mut cursor = None;
        let mut models = Vec::new();
        self.efforts.clear();
        for _ in 0..16 {
            let page = self.call(
                "model/list",
                &json!({"modelProvider":"openai","includeHidden":false,"cursor":cursor,"limit":100}),
                cancel,
            )?;
            for m in page["data"].as_array().ok_or(MODELS)? {
                if m["hidden"] == false {
                    let model = field(m, "model").map_err(|_| MODELS)?;
                    if models.len() >= 512 {
                        return Err(MODELS);
                    }
                    if !models.contains(&model) {
                        let mut levels = Vec::new();
                        for option in m["supportedReasoningEfforts"]
                            .as_array()
                            .into_iter()
                            .flatten()
                        {
                            if let Some(
                                level @ ("none" | "minimal" | "low" | "medium" | "high" | "xhigh"),
                            ) = option["reasoningEffort"].as_str()
                                && !levels.iter().any(|v| v == level)
                            {
                                levels.push(level.to_owned());
                            }
                        }
                        if !levels.is_empty() {
                            let default = m["defaultReasoningEffort"]
                                .as_str()
                                .and_then(|level| levels.iter().find(|v| *v == level))
                                .cloned();
                            self.efforts.insert(
                                model.clone(),
                                crate::connection::ReasoningEfforts { levels, default },
                            );
                        }
                        models.push(model);
                    }
                }
            }
            if page["nextCursor"].is_null() {
                if models.is_empty() {
                    return Err(MODELS);
                }
                let billing = if self.wire.verified() {
                    Billing::Subscription
                } else {
                    Billing::Unknown
                };
                return Ok(Capabilities {
                    provider: CliProvider::Codex,
                    account,
                    billing,
                    models,
                });
            }
            cursor = Some(field(&page, "nextCursor").map_err(|_| MODELS)?);
        }
        Err(MODELS)
    }
}

impl<W: Wire> CliSession for &mut Client<W> {
    fn discover(&mut self, cancel: &AtomicBool) -> Result<Capabilities> {
        self.current(cancel)
    }
    fn turn(
        self,
        request: VerifiedTurn<'_>,
        cancel: &AtomicBool,
        update: impl FnMut(&str),
    ) -> Result<String> {
        if !self.wire.verified() {
            return Err(SCOPE);
        }
        if let Some(level) = &self.effort
            && !self
                .efforts
                .get(request.model())
                .is_some_and(|options| options.levels.contains(level))
        {
            return Err("Reasoning effort no longer available. Reconnect in AI models.");
        }
        let cwd = self.wire.cwd()?.to_owned();
        let params = json!({
            "cwd":cwd, "model":request.model(), "modelProvider":"openai",
            "ephemeral":true, "approvalPolicy":"never", "sandbox":"read-only",
            "config":{"web_search":"disabled","features.shell_tool":false,"features.apply_patch_freeform":false,"features.multi_agent":false}
        });
        let info = self.call("thread/start", &params, cancel)?;
        if info["model"] != request.model()
            || info["cwd"] != cwd
            || info
                .get("instructionSources")
                .is_some_and(|v| v.as_array().is_none_or(|a| !a.is_empty()))
            || info["modelProvider"] != "openai"
            || info["approvalPolicy"] != "never"
            || info["sandbox"]["type"] != "readOnly"
            || info["sandbox"]["networkAccess"] != false
        {
            return Err(SCOPE);
        }
        let thread = self.checked_thread(&info["thread"], request.model())?;
        let mut params = json!({
            "threadId":thread,"model":request.model(),
            "input":[{"type":"text","text":request.prompt()}]
        });
        if let Some(level) = self.effort.take() {
            params["effort"] = json!(level);
        }
        let turn = self.start_turn(&thread, request.model(), &params, cancel)?;
        let result = self.stream(&thread, &turn, request.model(), cancel, update);
        if result.is_err() || cancel.load(Ordering::Relaxed) {
            self.next += 1;
            self.trace.send("turn/interrupt");
            self.wire.interrupt(&json!({"id":self.next,"method":"turn/interrupt","params":{"threadId":thread,"turnId":turn}}));
        }
        result
    }
}

#[cfg(test)]
mod tests;
