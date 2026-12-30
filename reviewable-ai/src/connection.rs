//! Window-local connections. A single owner serializes protocol frames and
//! drops the subprocess and its private credentials off the UI thread.
use crate::{Agent, Billing, Capabilities, Choice, Session, codex::Codex, grok, worker::Process};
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
struct Request {
    effort: Option<String>,
    model: String,
    prompt: String,
    cancel: Arc<AtomicBool>,
    output: mpsc::Sender<Event>,
}
enum Event {
    Chunk(String),
    Done(std::result::Result<String, String>),
}

/// Authenticated session handle. Never included in history or the HTTP registry.
#[derive(Clone)]
pub struct Connection {
    efforts: Arc<std::collections::HashMap<String, Vec<String>>>,
    capabilities: Arc<Capabilities>,
    sender: mpsc::SyncSender<Request>,
    owner: Arc<std::thread::JoinHandle<()>>,
}
impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection")
            .field("agent", &self.capabilities.agent)
            .finish_non_exhaustive()
    }
}
impl Connection {
    pub(crate) fn start(
        process: Process,
        cancel: &AtomicBool,
        open: impl FnOnce(&str) -> Result<()>,
    ) -> Result<Self> {
        let (mut client, caps) = match process.agent() {
            Agent::Codex => {
                let mut codex = Codex::probe(process, cancel)?;
                codex.login(cancel, open)?;
                let caps = codex.discover(cancel)?;
                (Client::Codex(codex), caps)
            }
            Agent::GrokBuild => {
                let (grok, caps) = grok::Signed::start(process, cancel, open)?;
                (Client::Grok(grok), caps)
            }
        };
        if caps.billing != Billing::Subscription
            || caps.models.is_empty()
            || cancel.load(Ordering::Relaxed)
        {
            return Err("No verified subscription models available.");
        }
        let efforts = match &client {
            Client::Codex(c) => c.efforts().clone(),
            Client::Grok(_) => std::collections::HashMap::new(),
        };
        let capabilities = Arc::new(caps);
        let account = Arc::clone(&capabilities);
        let (sender, rx) = mpsc::sync_channel::<Request>(1);
        let owner = std::thread::Builder::new()
            .name("subscription-session".into())
            .spawn(move || {
                while let Ok(request) = rx.recv() {
                    if request.cancel.load(Ordering::Relaxed) {
                        continue;
                    }
                    let choice = Choice {
                        agent: account.agent,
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
                    // Only an explicit rejection of an unstarted turn leaves
                    // the wire synchronized. User Retry goes through discovery again.
                    let code = match &mut client {
                        Client::Codex(c) => c.take_rejection(),
                        Client::Grok(_) => None,
                    };
                    let retryable = matches!(code, Some(-32001 | -32602));
                    let failed = result.is_err() && !retryable;
                    let result = result.map_err(|reason| match code {
                        Some(code) if retryable => {
                            format!("Codex turn/start RPC error {code}. Try again.")
                        }
                        Some(code) => {
                            format!("Codex turn/start RPC error {code}. Reconnect in AI models.")
                        }
                        None => reason.to_owned(),
                    });
                    let _ = request.output.send(Event::Done(result));
                    if failed {
                        break;
                    }
                }
            })
            .map_err(|_| CLOSED)?;
        Ok(Self {
            capabilities,
            efforts: Arc::new(efforts),
            sender,
            owner: Arc::new(owner),
        })
    }

    /// Whether the protocol worker ended after a failed or interrupted turn.
    #[must_use]
    pub fn closed(&self) -> bool {
        self.owner.is_finished()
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
        self.efforts.get(model).map_or(&[], Vec::as_slice)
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
        mut update: impl FnMut(&str),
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
            .try_send(Request {
                effort: effort.map(str::to_owned),
                model: model.into(),
                prompt: prompt.into(),
                output,
                cancel: Arc::clone(&stop),
            })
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
                Ok(Event::Done(result)) => return result,
                Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(CLOSED.into()),
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
