//! Window-local connections. A single owner serializes protocol frames and
//! drops the subprocess and its private credentials off the UI thread.
use crate::installation::{Login, SavedLogin};
use crate::{
    Billing, Capabilities, CliModelChoice, CliProvider, CliSession, codex::Codex, grok,
    worker::Process,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::Duration;
type Result<T> = std::result::Result<T, &'static str>;
const CLOSED: &str = "CLI session ended. Reconnect in AI models.";

enum Client {
    Codex(Codex),
    Grok(grok::Signed),
}
/// Reasoning options advertised together for one model.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReasoningEfforts {
    /// Supported levels in provider order.
    pub levels: Vec<String>,
    /// The advertised default when it is also supported.
    pub default: Option<String>,
}
pub(crate) type Efforts = std::collections::HashMap<String, ReasoningEfforts>;
type Catalog = (Capabilities, Efforts);
enum Command {
    Turn(Request),
    Refresh(mpsc::Sender<Result<Catalog>>),
}

impl Client {
    fn refresh(&mut self, signed_in: &Capabilities) -> Result<Catalog> {
        let cancel = AtomicBool::new(false);
        let (caps, efforts) = match self {
            Self::Codex(c) => (c.refresh(&cancel)?, c.efforts().clone()),
            Self::Grok(g) => (g.refresh(&cancel)?, Efforts::new()),
        };
        if caps.provider != signed_in.provider
            || caps.account != signed_in.account
            || caps.billing != Billing::Subscription
            || caps.models.is_empty()
        {
            return Err(CLOSED);
        }
        Ok((caps, efforts))
    }
}

struct Request {
    effort: Option<String>,
    model: String,
    prompt: String,
    cancel: Arc<AtomicBool>,
    output: mpsc::Sender<Event>,
}
enum Event {
    Chunk(String),
    Done(
        std::result::Result<String, String>,
        crate::provider::InputUsage,
    ),
}

/// Authenticated session handle. Never included in history or the HTTP registry.
#[derive(Clone)]
pub struct Connection {
    paths: Arc<crate::worker::SessionPaths>,
    reference: Option<SavedLogin>,
    saved: Arc<AtomicBool>,
    efforts: Arc<Efforts>,
    capabilities: Arc<Capabilities>,
    sender: mpsc::SyncSender<Command>,
    owner: Arc<std::thread::JoinHandle<()>>,
}
impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection")
            .field("provider", &self.capabilities.provider)
            .finish_non_exhaustive()
    }
}
impl Connection {
    pub(crate) fn start(
        process: Process,
        cancel: &AtomicBool,
        mut login: Option<Login>,
        open: impl FnOnce(&str) -> Result<()>,
    ) -> Result<Self> {
        let paths = Arc::clone(&process.paths);
        let (mut client, caps) = match process.provider() {
            CliProvider::Codex => {
                crate::codex::trace::event("session connecting");
                let mut codex = Codex::probe(process, cancel)?;
                let caps = if let Some(session) = login.as_mut()
                    && let Some(account) = session.account().map(str::to_owned)
                {
                    let result = codex.resume(&account, cancel);
                    // A verified user and workspace can rotate tokens even if
                    // quota or catalog checks subsequently deny a connection.
                    if codex.observed_account() == Some(&account) {
                        session.sync(codex.home(), &account, cancel)?;
                    }
                    result?
                } else {
                    codex.login(cancel, open)?;
                    codex.discover(cancel)?
                };
                crate::codex::trace::event("session authenticated");
                (Client::Codex(codex), caps)
            }
            CliProvider::GrokBuild => {
                let (grok, caps) = grok::Signed::start(process, cancel, open)?;
                (Client::Grok(grok), caps)
            }
        };
        if caps.billing != Billing::Subscription
            || caps.models.is_empty()
            || cancel.load(Ordering::Relaxed)
        {
            return Err("No verified CLI models available.");
        }
        let efforts = match &client {
            Client::Codex(c) => c.efforts().clone(),
            Client::Grok(_) => std::collections::HashMap::new(),
        };
        if let (Client::Codex(c), Some(session)) = (&client, login.as_mut())
            && session.account().is_none()
            && session.sync(c.home(), &caps.account, cancel).is_err()
        {
            login = None;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        let reference = login.as_ref().and_then(Login::reference);
        let saved = Arc::new(AtomicBool::new(reference.is_some()));
        let status = Arc::clone(&saved);
        let capabilities = Arc::new(caps);
        let mut sync = move |client: &Client, account: &str| {
            if let (Client::Codex(c), Some(session)) = (client, login.as_mut())
                && c.observed_account() == Some(account)
                && session
                    .sync(c.home(), account, &AtomicBool::new(false))
                    .is_err()
            {
                status.store(false, Ordering::Relaxed);
                login = None;
            }
        };
        let account = Arc::clone(&capabilities);
        let (sender, rx) = mpsc::sync_channel::<Command>(1);
        let owner = std::thread::Builder::new()
            .name("cli-session".into())
            .spawn(move || {
                while let Ok(command) = rx.recv() {
                    let request = match command {
                        Command::Turn(request) => request,
                        Command::Refresh(reply) => {
                            let result = client.refresh(&account);
                            sync(&client, &account.account);
                            let failed = result.is_err();
                            if failed && account.provider == CliProvider::Codex {
                                crate::codex::trace::event("session closing refresh_failed");
                            }
                            let _ = reply.send(result);
                            if failed {
                                break;
                            }
                            continue;
                        }
                    };
                    if request.cancel.load(Ordering::Relaxed) {
                        continue;
                    }
                    let choice = CliModelChoice {
                        provider: account.provider,
                        account: account.account.clone(),
                        model: request.model,
                    };
                    let stream = |text: &str| {
                        if request.output.send(Event::Chunk(text.to_owned())).is_err() {
                            request.cancel.store(true, Ordering::Relaxed);
                        }
                    };
                    let result = match &mut client {
                        Client::Codex(c) => c.answer(
                            &choice,
                            request.effort,
                            &request.prompt,
                            &request.cancel,
                            stream,
                        ),
                        Client::Grok(g) => {
                            g.answer(&choice, &request.prompt, &request.cancel, stream)
                        }
                    };
                    sync(&client, &account.account);
                    // Only an explicit rejection of an unstarted turn leaves
                    // the wire synchronized. User Retry goes through discovery again.
                    let (code, usage) = match &mut client {
                        Client::Codex(c) => (c.take_rejection(), c.usage()),
                        Client::Grok(g) => (None, g.usage()),
                    };
                    let retryable = matches!(code, Some(-32001 | -32602));
                    let failed = result.is_err() && !retryable;
                    if account.provider == CliProvider::Codex {
                        crate::codex::trace::event(if retryable {
                            "session retained retryable_rejection"
                        } else if failed {
                            "session closing turn_failed"
                        } else {
                            "session retained turn_complete"
                        });
                    }
                    let result = result.map_err(|reason| match code {
                        Some(code) if retryable => {
                            format!("Codex turn/start RPC error {code}. Try again.")
                        }
                        Some(code) => {
                            format!("Codex turn/start RPC error {code}. Reconnect in AI models.")
                        }
                        None => reason.to_owned(),
                    });
                    let _ = request.output.send(Event::Done(result, usage));
                    if failed {
                        break;
                    }
                }
            })
            .map_err(|_| CLOSED)?;
        Ok(Self {
            paths,
            reference,
            saved,
            capabilities,
            efforts: Arc::new(efforts),
            sender,
            owner: Arc::new(owner),
        })
    }

    /// Recheck the signed-in account and catalog on the same protocol worker.
    /// No prompt, code or new login is involved. Dropping the receiver leaves
    /// the worker free to finish the exchange without interrupting a turn.
    ///
    /// # Errors
    /// Returns an error on cancellation, a busy CLI or a failed account check.
    pub fn refresh(&self, cancel: &AtomicBool) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        self.sender
            .try_send(Command::Refresh(tx))
            .map_err(|e| match e {
                mpsc::TrySendError::Full(_) => "CLI is busy. Try again.",
                mpsc::TrySendError::Disconnected(_) => CLOSED,
            })?;
        while !cancel.load(Ordering::Relaxed) {
            match rx.recv_timeout(Duration::from_millis(40)) {
                Ok(result) => {
                    let (caps, efforts) = result?;
                    return Ok(Self {
                        capabilities: Arc::new(caps),
                        efforts: Arc::new(efforts),
                        ..self.clone()
                    });
                }
                Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(CLOSED),
            }
        }
        Err("Cancelled")
    }

    /// Handle for explicitly disconnecting this login, even if later refreshes fail.
    #[must_use]
    pub fn login_reference(&self) -> Option<SavedLogin> {
        self.reference.clone()
    }

    /// Whether the most recent Codex credentials were saved for future sessions.
    #[must_use]
    pub fn saved_login(&self) -> bool {
        self.saved.load(Ordering::Relaxed)
    }

    /// Whether the protocol worker ended after a failed or interrupted turn.
    #[must_use]
    pub fn closed(&self) -> bool {
        self.owner.is_finished() || self.paths.blocked.load(Ordering::Acquire)
    }

    /// Whether an idle process needs a worker to check a new checkout.
    #[must_use]
    pub fn needs_check(&self) -> bool {
        self.paths.changed() && !self.closed()
    }

    /// Recheck the entry, target and private home off the UI thread.
    /// A conflict permanently retires this connection, including its clones.
    pub fn check_checkout(&self) {
        let _ = self.paths.check();
    }

    /// The models advertised by this window's login.
    #[must_use]
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// Send explicitly approved content after a fresh model and identity check.
    ///
    /// # Errors
    /// Rejects unavailable, expired or changed sessions without fallback.
    pub fn answer(
        &self,
        model: &str,
        prompt: &str,
        cancel: &AtomicBool,
        update: impl FnMut(&str),
    ) -> std::result::Result<String, String> {
        self.answer_with_effort(model, None, prompt, cancel, update)
    }

    /// Reasoning levels offered for this model at sign-in.
    #[must_use]
    pub fn efforts(&self, model: &str) -> &[String] {
        self.efforts
            .get(model)
            .map_or(&[], |options| options.levels.as_slice())
    }

    /// Model-specific options from the current connection catalog.
    #[must_use]
    pub fn reasoning_efforts(&self, model: &str) -> Option<&ReasoningEfforts> {
        self.efforts.get(model)
    }

    /// Send an approved request using a provider-advertised effort.
    ///
    /// # Errors
    /// Rejects unsupported efforts and expired sessions without fallback.
    pub fn answer_with_effort(
        &self,
        model: &str,
        effort: Option<&str>,
        prompt: &str,
        cancel: &AtomicBool,
        update: impl FnMut(&str),
    ) -> std::result::Result<String, String> {
        self.answer_measured(
            model,
            effort,
            prompt,
            cancel,
            update,
            &crate::provider::UsageLog::default(),
        )
    }

    /// Send a turn and record only provider-reported numeric token counts.
    ///
    /// # Errors
    /// Rejects unsupported efforts and expired sessions without fallback.
    pub fn answer_measured(
        &self,
        model: &str,
        effort: Option<&str>,
        prompt: &str,
        cancel: &AtomicBool,
        mut update: impl FnMut(&str),
        usage: &crate::provider::UsageLog,
    ) -> std::result::Result<String, String> {
        if effort.is_some_and(|level| !self.efforts(model).iter().any(|v| v == level)) {
            return Err("Unsupported reasoning effort.".into());
        }
        if !self.capabilities.models.iter().any(|m| m == model) || cancel.load(Ordering::Relaxed) {
            return Err(CLOSED.into());
        }
        let (output, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.sender
            .try_send(Command::Turn(Request {
                effort: effort.map(str::to_owned),
                model: model.into(),
                prompt: prompt.into(),
                output,
                cancel: Arc::clone(&stop),
            }))
            .map_err(|e| match e {
                mpsc::TrySendError::Full(_) => "CLI is busy. Try again.",
                mpsc::TrySendError::Disconnected(_) => CLOSED,
            })?;
        loop {
            if cancel.load(Ordering::Relaxed) {
                stop.store(true, Ordering::Relaxed);
                return Err("Cancelled".into());
            }
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(Event::Chunk(text)) => update(&text),
                Ok(Event::Done(result, report)) => {
                    usage.record(report);
                    return result;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(CLOSED.into()),
            }
        }
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests;
