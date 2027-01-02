//! One connection per analyzed provider. Only the worker owns the
//! subprocess. The connection owns any PR checkout. Dropping the last
//! client disconnects the queue without waiting on the UI thread.
use super::{Conn, file_uri};
use crate::analysis::Encoding;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

pub(crate) fn shows_project_phase(file: &str) -> bool {
    super::interaction::rust_source(file)
}

pub(crate) fn client_for<'a>(
    index: Option<&'a crate::symbols::SymbolIndex>,
    interactive: Option<&'a Arc<Client>>,
    file: &str,
) -> Option<&'a Arc<Client>> {
    index
        .and_then(|idx| idx.hover_client(file))
        .or_else(|| interactive.filter(|_| crate::analysis::interaction::rust_source(file)))
}

/// Validate the displayed position and translate its source byte to the
/// zero-based UTF-16 coordinates used by the hover worker.
pub(crate) fn hover_position(
    index: &crate::symbols::SymbolIndex,
    file: &str,
    name: &str,
    line: u32,
    column: u32,
) -> Option<(u32, u32)> {
    let text = index.line_text(file, line)?;
    let byte = usize::try_from(column).ok()?;
    if !text.get(byte..)?.starts_with(name) {
        return None;
    }
    Some((
        line.checked_sub(1)?,
        u32::try_from(text.get(..byte)?.encode_utf16().count()).ok()?,
    ))
}

#[derive(Debug)]
pub(crate) struct Client {
    pub(super) recovery: Arc<super::recovery::Control>,
    pub(crate) focus: super::schedule::Focus,
    tx: mpsc::SyncSender<Request>,
    #[cfg(test)]
    worker: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
pub(crate) struct Ticket {
    cancel: Arc<AtomicBool>,
    preview: Arc<OnceLock<Info>>,
    result: Arc<OnceLock<Option<Info>>>,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Ticket {
    pub(crate) fn preview(&self) -> Option<&Info> {
        self.preview.get()
    }
    pub(crate) fn complete(&self) -> bool {
        self.result.get().is_some()
    }

    pub(crate) fn info(&self) -> Option<&Info> {
        self.result.get()?.as_ref()
    }
    #[cfg(test)]
    pub(crate) fn text(&self) -> Option<&str> {
        Some(&self.info()?.text)
    }
}

struct Request {
    file: String,
    line: u32,
    column: u32,
    cancel: Arc<AtomicBool>,
    preview: Arc<OnceLock<Info>>,
    result: Arc<OnceLock<Option<Info>>>,
    wake_preview: Box<dyn Fn() + Send>,
    wake: Box<dyn FnOnce() + Send>,
}

impl Client {
    pub(crate) fn generation(&self) -> u64 {
        self.recovery.epoch()
    }

    pub(crate) fn dependency_offer(&self) -> Option<super::recovery::Offer> {
        self.recovery.offer()
    }

    #[cfg(test)]
    pub(crate) fn set_dependency_offer(&self, offer: super::recovery::Offer) {
        self.recovery.set_offer(offer);
    }

    // Only the standalone benchmark may wait for shutdown. Dropping a
    // normal client on the UI thread must remain nonblocking.
    #[cfg(test)]
    pub(crate) fn finish_benchmark(self) {
        drop(self.tx);
        self.worker
            .expect("real hover worker")
            .join()
            .expect("hover shutdown");
    }

    #[cfg(test)]
    fn fixture(tx: mpsc::SyncSender<Request>) -> Self {
        Self {
            tx,
            #[cfg(test)]
            worker: None,
            focus: super::schedule::Focus::default(),
            recovery: Arc::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn request(
        &self,
        file: &str,
        line: u32,
        column: u32,
        wake: impl FnOnce() + Send + 'static,
    ) -> Option<Ticket> {
        self.request_with_preview(file, line, column, || {}, wake)
    }

    pub(crate) fn request_with_preview(
        &self,
        file: &str,
        line: u32,
        column: u32,
        wake_preview: impl Fn() + Send + 'static,
        wake: impl FnOnce() + Send + 'static,
    ) -> Option<Ticket> {
        let ticket = Ticket::default();
        let sent = self.tx.try_send(Request {
            file: file.to_owned(),
            line,
            column,
            cancel: Arc::clone(&ticket.cancel),
            preview: Arc::clone(&ticket.preview),
            wake_preview: Box::new(wake_preview),
            result: Arc::clone(&ticket.result),
            wake: Box::new(wake),
        });
        match sent {
            Err(mpsc::TrySendError::Full(_)) => return None,
            Err(mpsc::TrySendError::Disconnected(_)) => {
                let _ = ticket.result.set(None);
            }
            Ok(()) => {}
        }
        Some(ticket)
    }
}

// The definition pump and the persistent worker own this inbox in turn.
// No second server, stdin writer or reader competes for the snapshot.
pub(super) struct Inbox {
    pub(super) client: Arc<Client>,
    rx: mpsc::Receiver<Request>,
    sources: targets::Sources,
    waiting: Option<Request>,
}

impl Inbox {
    pub(super) fn new(files: Vec<(String, String)>) -> Self {
        let (tx, rx) = mpsc::sync_channel(2);
        Self {
            client: Arc::new(Client {
                focus: super::schedule::Focus::default(),
                recovery: Arc::default(),
                tx,
                #[cfg(test)]
                worker: None,
            }),
            rx,
            sources: targets::Sources::new(files),
            waiting: None,
        }
    }

    pub(super) fn requested(&mut self) -> bool {
        if self.waiting.is_none() {
            self.waiting = self.rx.try_recv().ok();
        }
        self.waiting.is_some()
    }

    pub(super) fn serve(&mut self, conn: &mut Conn, root: &std::path::Path) {
        if let Some(req) = self.waiting.take() {
            answer(conn, root, &mut self.sources, req);
        }
    }
}

fn answer(conn: &mut Conn, root: &std::path::Path, sources: &mut targets::Sources, req: Request) {
    if !req.cancel.load(Ordering::Relaxed) {
        let text = query(conn, root, sources, &req);
        if !req.cancel.load(Ordering::Relaxed) {
            let _ = req.result.set(text);
            (req.wake)();
        }
    }
}

pub(super) fn start(
    mut conn: Conn,
    root: PathBuf,
    files: &[(String, String)],
) -> Option<Arc<Client>> {
    let Inbox {
        client,
        mut rx,
        mut sources,
        waiting,
    } = conn
        .inbox
        .take()
        .unwrap_or_else(|| Inbox::new(files.to_vec()));
    conn.rust.control = Arc::downgrade(&client.recovery);
    let jobs = client.recovery.connect(&conn.rust);
    let worker = std::thread::Builder::new()
        .name("language-hover".into())
        .spawn(move || {
            if let Some(req) = waiting {
                answer(&mut conn, &root, &mut sources, req);
            }
            loop {
                if let Ok(job) = jobs.try_recv() {
                    // Lend the same interactive queue to the definition sweep. Holding
                    // the client between jobs would prevent disconnect on tab close.
                    if let Some(client) = job.index.rust_hover.clone() {
                        conn.inbox = Some(Inbox {
                            client,
                            rx,
                            sources,
                            waiting: None,
                        });
                        job.run(&mut conn, &root);
                        let inbox = conn
                            .inbox
                            .take()
                            .expect("refresh preserves the hover queue");
                        rx = inbox.rx;
                        sources = inbox.sources;
                    }
                }
                let req = match rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(req) => req,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if !conn.drain(Duration::from_millis(5)) {
                            break;
                        }
                        continue;
                    }
                };
                answer(&mut conn, &root, &mut sources, req);
            }
            let _ = conn.request("shutdown", &Value::Null);
            let _ = conn.notify("exit", &Value::Null);
            drop(conn);
        })
        .ok()?;
    #[cfg(not(test))]
    drop(worker);
    #[cfg(test)]
    let client = {
        let mut client = client;
        if let Some(owned) = Arc::get_mut(&mut client) {
            owned.worker = Some(worker);
        }
        client
    };
    Some(client)
}

mod targets;
pub(crate) use targets::{Source, Target};

#[derive(Debug, Default)]
pub(crate) struct Info {
    pub(crate) text: String,
    pub(crate) module: Option<String>,
    pub(crate) tokens: Vec<crate::highlight::TokenSpan>,
    pub(crate) targets: Vec<Target>,
}

impl From<&str> for Info {
    fn from(text: &str) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

fn service_signature(contents: &Value) -> Option<String> {
    if let Some(items) = contents.as_array() {
        return items.iter().find_map(service_signature);
    }
    let raw = contents.as_str().or_else(|| contents["value"].as_str())?;
    let code = if contents["kind"] == "plaintext" || contents.get("language").is_some() {
        raw
    } else {
        raw.trim_start()
            .strip_prefix("```")
            .and_then(|tail| tail.split_once('\n'))
            .map_or(raw, |(_, code)| code)
    };
    code.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("```"))
        .map(|line| line.chars().take(512).collect())
}

fn service_hover(
    conn: &mut Conn,
    root: &std::path::Path,
    sources: &mut targets::Sources,
    req: &Request,
    params: &Value,
) -> Option<Info> {
    let response = ask(conn, req, "textDocument/hover", params)?;
    let text = service_signature(response.pointer("/result/contents")?)?;
    let tokens = crate::highlight::highlight_source(&req.file, &text)
        .and_then(|mut h| h.lines.pop())
        .unwrap_or_default();
    let mut info = Info {
        text,
        tokens,
        ..Info::default()
    };
    if conn.supports_type && !req.cancel.load(Ordering::Relaxed) {
        let _ = req.preview.set(Info {
            text: info.text.clone(),
            tokens: info.tokens.clone(),
            ..Info::default()
        });
        (req.wake_preview)();
        if let Some(reply) = ask(conn, req, "textDocument/typeDefinition", params)
            && super::first_location(Some(&reply["result"]), root).is_some()
        {
            info.targets = targets::resolve_encoded(
                root,
                sources,
                &reply["result"],
                &info.text,
                &req.cancel,
                conn.encoding,
            );
        }
    }
    Some(info)
}
fn query(
    conn: &mut Conn,
    root: &std::path::Path,
    sources: &mut targets::Sources,
    req: &Request,
) -> Option<Info> {
    let uri = file_uri(&root.join(&req.file)).ok()?;
    let character = if conn.encoding == Encoding::Utf8 {
        sources.byte_column(&req.file, req.line, req.column)?
    } else {
        req.column
    };
    let params =
        json!({"textDocument":{"uri":uri},"position":{"line":req.line,"character":character}});
    if conn.kind != super::AnalyzerKind::Rust {
        return service_hover(conn, root, sources, req, &params);
    }
    let mut unknown = false;
    let mut read = |conn: &mut Conn| {
        let response = ask(conn, req, "textDocument/hover", &params)?;
        let contents = response.pointer("/result/contents")?;
        unknown = contents["value"].as_str().is_some_and(|text| {
            text.split("\n---")
                .next()
                .is_some_and(|header| header.contains("{unknown}"))
        });
        Some((
            signature(contents)?,
            contents["value"].as_str().and_then(module_path),
        ))
    };
    // A cold workspace can briefly return no hover even for a primitive.
    // drain() returns after a single quiet poll, so use an explicit deadline.
    // Do not retry a full timeout or hold up a newer hover.
    let started = std::time::Instant::now();
    let resolved = read(conn).or_else(|| {
        if started.elapsed() >= Duration::from_secs(30) {
            return None;
        }
        let retry_at = std::time::Instant::now() + Duration::from_millis(350);
        while std::time::Instant::now() < retry_at {
            if req.cancel.load(Ordering::Relaxed) || !conn.drain(Duration::from_millis(40)) {
                return None;
            }
        }
        read(conn)
    });
    let Some((text, module)) = resolved else {
        if !unknown {
            return None;
        }
        let reply = ask(conn, req, "textDocument/definition", &params)?;
        let text = sources.declared(root, &reply["result"], &req.cancel)?;
        // The annotation is exact source text, not an inferred concrete
        // type. Keep it distinct and do not synthesize clickable targets.
        return Some(Info {
            text,
            module: Some("Declared type".into()),
            ..Info::default()
        });
    };
    let tokens = crate::highlight::highlight_source("hover.rs", &text)
        .and_then(|mut h| h.lines.pop())
        .unwrap_or_default();
    // Definition lookup and dependency highlighting must not hold up the signature.
    if req.cancel.load(Ordering::Relaxed) {
        return None;
    }
    let _ = req.preview.set(Info {
        text: text.clone(),
        module: module.clone(),
        tokens: tokens.clone(),
        targets: Vec::new(),
    });
    crate::timing::detail(format_args!(
        "hover_preview_ms={}",
        started.elapsed().as_millis()
    ));
    (req.wake_preview)();
    let mut targets = Vec::new();
    if let Some(reply) = ask(conn, req, "textDocument/typeDefinition", &params) {
        targets = targets::resolve(root, sources, &reply["result"], &text, &req.cancel);
    }
    let module = module.or_else(|| {
        let first = targets.first().filter(|t| t.primary)?;
        let params = json!({"textDocument":{"uri":first.uri},"position":first.position});
        let reply = ask(conn, req, "textDocument/hover", &params)?;
        module_path(reply.pointer("/result/contents/value")?.as_str()?)
    });
    Some(Info {
        text,
        module,
        tokens,
        targets,
    })
}

fn module_path(markdown: &str) -> Option<String> {
    let (path, rest) = rust_block(markdown)?;
    rust_block(rest)?;
    (!path.is_empty()
        && path.len() <= 180
        && path
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':')))
    .then(|| path.to_owned())
}

fn ask(conn: &mut Conn, req: &Request, method: &str, params: &Value) -> Option<Value> {
    if req.cancel.load(Ordering::Relaxed) {
        return None;
    }
    let id = conn.request(method, params).ok()?;
    // The first type query can load a large dependency graph. Leaving the
    // token still cancels promptly via wait_id's short polling interval.
    let Ok(response) = conn.wait_id(id, &req.cancel, Duration::from_secs(30)) else {
        let _ = conn.notify("$/cancelRequest", &json!({"id": id}));
        return None;
    };
    Some(response)
}

// Render only a compact signature as inert text. rust-analyzer commonly
// sends a module path, then a Rust code fence, then Markdown documentation.
fn signature(contents: &Value) -> Option<String> {
    if let Some(parts) = contents.as_array() {
        return parts
            .iter()
            .filter(|part| part["language"] == "rust")
            .find_map(signature)
            .or_else(|| parts.iter().find_map(signature));
    }
    let text = contents
        .as_str()
        .or_else(|| contents.get("value")?.as_str())?;
    let header = text.split("\n---").next()?.trim();
    let code = if let Some((first, rest)) = rust_block(header) {
        // A second adjacent code block follows a module path. Never
        // search beyond prose, which may contain unrelated examples.
        if first
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':'))
        {
            rust_block(rest).map_or(first, |(body, _)| body)
        } else {
            first
        }
    } else {
        if contents.get("kind").and_then(Value::as_str) == Some("markdown") {
            return None;
        }
        header.lines().next()?
    };
    // Rust-analyzer expands fields below a nominal type's declaration.
    // Keep the complete header when only the body failed to resolve.
    if let Some((first, fields)) = code.split_once('\n')
        && fields.contains("{unknown}")
        && fields.trim_end().ends_with('}')
        && let Some(header) = first.trim_end().strip_suffix(" {")
        && header
            .split_whitespace()
            .any(|word| matches!(word, "struct" | "enum" | "union"))
    {
        return compact(header);
    }
    compact(code)
}

fn compact(code: &str) -> Option<String> {
    let mut result = code.lines().map(str::trim).collect::<Vec<_>>().join(" ");
    if result.is_empty() || result.contains("{unknown}") {
        return None;
    }
    if let Some((end, _)) = result.char_indices().nth(180) {
        result.truncate(end);
        result.push('…');
    }
    Some(result)
}

fn rust_block(text: &str) -> Option<(&str, &str)> {
    let (lang, block) = text.trim_start().strip_prefix("```")?.split_once('\n')?;
    if !matches!(lang.trim(), "" | "rust") {
        return None;
    }
    let (body, rest) = block.split_once("```")?;
    Some((body.trim(), rest))
}

#[cfg(test)]
pub(crate) fn fixture() -> (Arc<Client>, impl Fn(&str) -> (String, u32, u32)) {
    let (tx, rx) = mpsc::sync_channel(2);
    let reply = move |text: &str| {
        let req: Request = rx.try_recv().unwrap();
        req.result
            .set((!text.is_empty()).then(|| text.into()))
            .unwrap();
        (req.wake)();
        (req.file, req.line, req.column)
    };
    (Arc::new(Client::fixture(tx)), reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_regression_hover_examples_do_not_replace_signatures() {
        for kind in ["plaintext", "markdown"] {
            let content =
                json!({"kind":kind,"value":"x: Item\n\nExample\n```python\nwrong()\n```"});
            assert_eq!(
                super::service_signature(&content).as_deref(),
                Some("x: Item")
            );
        }
    }

    #[test]
    fn reads_standard_hover_formats_without_the_documentation() {
        for (content, expected) in [
            (
                json!({"kind":"markdown","value":"```python\ndef ping() -> int\n```\nNotes"}),
                "def ping() -> int",
            ),
            (
                json!([{"language":"java","value":"int Probe.ping()"},"docs"]),
                "int Probe.ping()",
            ),
            (json!("func ping() int\nnotes"), "func ping() int"),
        ] {
            assert_eq!(
                super::service_signature(&content).as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn extracts_rust_signature_without_docs_or_example() {
        let content = json!({"kind":"markdown", "value":"```rust\napp::model\n```\n\n```rust\nfn load(\n    id: u32\n) -> User\n```\n\n---\n\nExample\n```rust\nload(7)\n```"});
        assert_eq!(
            signature(&content).as_deref(),
            Some("fn load( id: u32 ) -> User")
        );
        assert_eq!(
            signature(&json!({"kind":"plaintext","value":"let n: usize"})).as_deref(),
            Some("let n: usize")
        );
        assert_eq!(
            signature(&json!(["module", {"language":"rust","value":"let u: User"}])).as_deref(),
            Some("let u: User")
        );
        assert!(signature(&json!({"kind":"markdown","value":"[link](file:///etc)"})).is_none());
        assert!(signature(&Value::Null).is_none());
        assert_eq!(
            signature(&json!("é".repeat(300))).unwrap().chars().count(),
            181
        );
    }

    #[test]
    fn unknown_fields_keep_the_enclosing_declaration() {
        let response = json!({"kind":"markdown","value":"```rust\napp::toolbar\n```\n\n```rust\npub(super) struct Props<T> {\n    pub token: {unknown},\n    pub offer: T,\n}\n```"});
        assert_eq!(
            signature(&response).as_deref(),
            Some("pub(super) struct Props<T>")
        );
        let unknown_header = json!({"kind":"markdown","value":"```rust\nstruct Props<T = {unknown}> {\n    token: T,\n}\n```"});
        assert!(signature(&unknown_header).is_none());
    }

    #[test]
    fn unknown_types_do_not_add_a_placeholder_to_the_toolbar() {
        for text in ["let ctx: {unknown}", "let pointer: Option<{unknown}>"] {
            let response = json!({"kind":"markdown","value":format!("\n```rust\n{text}\n```\n\n---\nno Drop")});
            assert_eq!(signature(&response), None);
        }
    }

    #[test]
    fn documentation_cannot_replace_the_signature() {
        let md = json!({"kind":"markdown", "value":"```rust\nconst LABEL: &str = \"a  b\"\n```\nExample\n```rust\nexample()\n```"});
        assert_eq!(
            signature(&md).as_deref(),
            Some("const LABEL: &str = \"a  b\"")
        );
        let legacy = json!([{"language":"rust","value":"let x: u8"}, "documentation"]);
        assert_eq!(signature(&legacy).as_deref(), Some("let x: u8"));
    }

    #[test]
    fn only_a_full_queue_needs_a_retry() {
        let (tx, rx) = mpsc::sync_channel(1);
        let client = Client::fixture(tx);
        drop(client.request("a.rs", 0, 0, || {}).unwrap());
        assert!(client.request("a.rs", 0, 1, || {}).is_none());
        assert!(rx.try_recv().unwrap().cancel.load(Ordering::Relaxed));
        assert!(client.request("a.rs", 0, 1, || {}).is_some());
        drop(rx);
        assert!(client.request("a.rs", 0, 2, || {}).is_some());
    }

    #[test]
    fn dropping_ticket_cancels_only_its_request() {
        let (tx, rx) = mpsc::sync_channel(2);
        let client = Client::fixture(tx);
        let old = client.request("src/main.rs", 0, 2, || {}).unwrap();
        let new = client.request("src/main.rs", 0, 5, || {}).unwrap();
        drop(old);
        let stale = rx.try_recv().unwrap();
        assert!(stale.cancel.load(Ordering::Relaxed));
        stale.result.set(Some("old".into())).unwrap();
        assert!(new.text().is_none());
        let current = rx.try_recv().unwrap();
        assert!(!current.cancel.load(Ordering::Relaxed));
        current.result.set(Some("new".into())).unwrap();
        assert_eq!(new.text(), Some("new"));
    }
}
