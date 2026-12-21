//! One rust-analyzer connection per analyzed index. Only the worker owns the
//! subprocess. PR checkouts can be removed after indexing. Dropping the last client
//! disconnects the queue without waiting on the UI thread.
use super::{AnalysisQuery, Conn, file_uri};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

#[derive(Debug)]
pub(crate) struct Client(mpsc::SyncSender<Request>);

#[derive(Default)]
pub(crate) struct Ticket {
    cancel: Arc<AtomicBool>,
    result: Arc<OnceLock<Option<String>>>,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Ticket {
    pub(crate) fn text(&self) -> Option<&str> {
        self.result.get()?.as_deref()
    }
}

struct Request {
    file: String,
    line: u32,
    column: u32,
    cancel: Arc<AtomicBool>,
    result: Arc<OnceLock<Option<String>>>,
    wake: Box<dyn FnOnce() + Send>,
}

impl Client {
    pub(crate) fn request(
        &self,
        file: &str,
        line: u32,
        column: u32,
        wake: impl FnOnce() + Send + 'static,
    ) -> Option<Ticket> {
        let ticket = Ticket::default();
        self.0
            .try_send(Request {
                file: file.to_owned(),
                line,
                column,
                cancel: Arc::clone(&ticket.cancel),
                result: Arc::clone(&ticket.result),
                wake: Box::new(wake),
            })
            .ok()?;
        Some(ticket)
    }
}

pub(super) fn start(
    mut conn: Conn,
    root: PathBuf,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
) -> Option<Arc<Client>> {
    let (tx, rx) = mpsc::sync_channel::<Request>(2);
    let opened: std::collections::HashSet<_> = queries.iter().map(|q| q.file.as_str()).collect();
    let mut documents: HashMap<_, _> = files
        .iter()
        .map(|(path, text)| {
            (
                path.clone(),
                (!opened.contains(path.as_str())).then(|| text.clone()),
            )
        })
        .collect();
    std::thread::Builder::new()
        .name("rust-hover".into())
        .spawn(move || {
            loop {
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
                if req.cancel.load(Ordering::Relaxed) {
                    continue;
                }
                let text = query(&mut conn, &root, &mut documents, &req);
                if !req.cancel.load(Ordering::Relaxed) {
                    let _ = req.result.set(text);
                    (req.wake)();
                }
            }
            let _ = conn.request("shutdown", &Value::Null);
            let _ = conn.notify("exit", &Value::Null);
            drop(conn);
        })
        .ok()?;
    Some(Arc::new(Client(tx)))
}

fn query(
    conn: &mut Conn,
    root: &std::path::Path,
    documents: &mut HashMap<String, Option<String>>,
    req: &Request,
) -> Option<String> {
    let uri = file_uri(&root.join(&req.file)).ok()?;
    if let Some(text) = documents.get_mut(&req.file)?.take() {
        conn.notify(
            "textDocument/didOpen",
            &json!({"textDocument": {
                "uri": uri, "languageId": "rust", "version": 1, "text": text
            }}),
        )
        .ok()?;
    }
    let id = conn
        .request(
            "textDocument/hover",
            &json!({
                "textDocument": {"uri": uri},
                "position": {"line": req.line, "character": req.column}
            }),
        )
        .ok()?;
    let response = conn.wait_id(id, &req.cancel, Duration::from_secs(3)).ok()?;
    signature(response.pointer("/result/contents")?)
}

// Render only a compact signature as inert text. rust-analyzer commonly
// sends a module path, then a Rust code fence, then Markdown documentation.
fn signature(contents: &Value) -> Option<String> {
    if let Some(parts) = contents.as_array() {
        return parts.iter().rev().find_map(signature);
    }
    let text = contents
        .as_str()
        .or_else(|| contents.get("value")?.as_str())?;
    let header = text.split("\n---").next()?.trim();
    let code = if header.contains("```") {
        header
            .split("```")
            .skip(1)
            .step_by(2)
            .filter_map(|block| {
                let (lang, body) = block.split_once('\n')?;
                matches!(lang.trim(), "rust" | "").then_some(body.trim())
            })
            .filter(|s| !s.is_empty())
            .last()?
    } else {
        if contents.get("kind").and_then(Value::as_str) == Some("markdown") {
            return None;
        }
        header.lines().next()?
    };
    let mut result = code.split_whitespace().collect::<Vec<_>>().join(" ");
    if result.is_empty() {
        return None;
    }
    if let Some((end, _)) = result.char_indices().nth(180) {
        result.truncate(end);
        result.push('…');
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn dropping_ticket_cancels_only_its_request() {
        let (tx, rx) = mpsc::sync_channel(2);
        let client = Client(tx);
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

#[cfg(test)]
pub(crate) fn fixture() -> (Arc<Client>, impl Fn(&str) -> (String, u32, u32)) {
    let (tx, rx) = mpsc::sync_channel(2);
    let reply = move |text: &str| {
        let req: Request = rx.try_recv().unwrap();
        req.result.set(Some(text.to_owned())).unwrap();
        (req.wake)();
        (req.file, req.line, req.column)
    };
    (Arc::new(Client(tx)), reply)
}
