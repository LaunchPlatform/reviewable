//! Project trust and the rust-analyzer index.
//!
//! Syntax navigation always runs. rust-analyzer runs only after the project is
//! trusted, as its own process, with build scripts and procedural macros off.
//! The manual says rust-analyzer assumes the code is trusted: a
//! `.cargo/config.toml` can still replace `rustc`, which is why this stays
//! behind the banner. Proc-macro libraries load into the analyzer process, so
//! that process is never the review window.

use std::fs;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use serde_json::Value;
use serde_json::json;

use crate::symbols::AnalysisQuery;
use crate::symbols::SemanticLink;

/// How far a project is allowed to go past the parser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrustChoice {
    /// First open. The banner is up and the index stays on syntax.
    Ask,
    /// The parser, including Rust module paths. rust-analyzer does not run.
    Syntax,
    /// rust-analyzer may index this project. Build scripts and proc macros stay off.
    Trusted,
}

pub enum AnalysisOutcome {
    Ready(Vec<SemanticLink>),
    Failed(String),
}

pub fn load_trust(root: &Path) -> TrustChoice {
    let Some(dir) = trust_dir() else {
        return TrustChoice::Ask;
    };
    load_trust_from(&dir, root)
}

pub fn store_trust(root: &Path, choice: TrustChoice) {
    let Some(dir) = trust_dir() else {
        return;
    };
    store_trust_at(&dir, root, choice);
}

fn trust_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("io.amendable", "Amendable", "reviewable")
        .map(|dirs| dirs.data_dir().join("trust"))
}

pub(crate) fn load_trust_from(dir: &Path, root: &Path) -> TrustChoice {
    let path = dir.join(trust_name(root));
    let Ok(text) = fs::read_to_string(path) else {
        return TrustChoice::Ask;
    };
    let mut lines = text.lines();
    let mode = lines.next().unwrap_or("");
    let saved = lines.next().unwrap_or("");
    if saved != root_key(root) {
        return TrustChoice::Ask;
    }
    match mode {
        "trusted" => TrustChoice::Trusted,
        "syntax" => TrustChoice::Syntax,
        _ => TrustChoice::Ask,
    }
}

pub(crate) fn store_trust_at(dir: &Path, root: &Path, choice: TrustChoice) {
    let mode = match choice {
        TrustChoice::Trusted => "trusted",
        TrustChoice::Syntax => "syntax",
        TrustChoice::Ask => return,
    };
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    let path = dir.join(trust_name(root));
    let body = format!("{mode}\n{}\n", root_key(root));
    let _ = fs::write(path, body);
}

fn trust_name(root: &Path) -> String {
    format!("{:016x}.txt", fnv(root_key(root).as_bytes()))
}

fn root_key(root: &Path) -> String {
    root.canonicalize()
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Run rust-analyzer over `queries` and return definition spans inside `root`.
///
/// `cancel` stops the process between requests. A missing binary is a failure
/// string, not a panic: syntax navigation keeps working.
pub fn index_with_rust_analyzer(
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
) -> AnalysisOutcome {
    let Some(bin) = rust_analyzer_bin() else {
        return AnalysisOutcome::Failed(
            "rust-analyzer is not installed. Navigation stays on syntax.".to_owned(),
        );
    };
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    match drive(&bin, &root, files, queries, cancel) {
        Ok(links) => AnalysisOutcome::Ready(links),
        Err(err) => AnalysisOutcome::Failed(err),
    }
}

fn rust_analyzer_bin() -> Option<PathBuf> {
    if command_ok("rust-analyzer") {
        return Some(PathBuf::from("rust-analyzer"));
    }
    if let Some(path) = std::env::var_os("HOME") {
        let candidate = PathBuf::from(path).join(".cargo/bin/rust-analyzer");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let candidate = PathBuf::from("/usr/local/cargo/bin/rust-analyzer");
    candidate.is_file().then_some(candidate)
}

fn command_ok(name: &str) -> bool {
    Command::new(name)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn drive(
    bin: &Path,
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
) -> Result<Vec<SemanticLink>, String> {
    let mut child = Command::new(bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("CARGO_NET_OFFLINE", "true")
        .current_dir(root)
        .spawn()
        .map_err(|err| format!("Could not start rust-analyzer: {err}"))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "rust-analyzer closed stdin".to_owned())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "rust-analyzer closed stdout".to_owned())?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || read_messages(stdout, tx));
    let mut conn = Conn {
        child,
        stdin,
        rx,
        next: 1,
        quiescent: false,
    };
    let result = drive_conn(&mut conn, root, files, queries, cancel);
    let _ = conn.child.kill();
    let _ = conn.child.wait();
    result
}

struct Conn {
    child: Child,
    stdin: std::process::ChildStdin,
    rx: mpsc::Receiver<Value>,
    next: i64,
    quiescent: bool,
}

fn drive_conn(
    conn: &mut Conn,
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
) -> Result<Vec<SemanticLink>, String> {
    let root_uri = file_uri(root);
    conn.request(
        "initialize",
        json!({
            "processId": std::process::id(),
            "rootUri": root_uri,
            "capabilities": {},
            "initializationOptions": {
                "checkOnSave": false,
                "diagnostics": { "enable": false },
                "cachePriming": { "enable": false },
                "cargo": {
                    "buildScripts": { "enable": false },
                    "extraArgs": ["--offline"]
                },
                "procMacro": { "enable": false }
            }
        }),
    )?;
    let init = conn.wait_id(1, cancel, Duration::from_secs(30))?;
    if init.get("error").is_some() {
        return Err("rust-analyzer rejected initialization.".to_owned());
    }
    conn.notify("initialized", json!({}))?;
    let sources: std::collections::HashMap<&str, &str> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let mut opened = std::collections::HashSet::new();
    for query in queries {
        if !opened.insert(query.file.as_str()) {
            continue;
        }
        let Some(text) = sources.get(query.file.as_str()) else {
            continue;
        };
        let path = root.join(&query.file);
        conn.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": file_uri(&path),
                    "languageId": "rust",
                    "version": 1,
                    "text": text,
                }
            }),
        )?;
    }
    let deadline = Instant::now() + Duration::from_secs(45);
    while !conn.quiescent && Instant::now() < deadline {
        if cancel.load(Ordering::Relaxed) {
            return Err("Indexing cancelled.".to_owned());
        }
        conn.drain(Duration::from_millis(200));
    }
    let mut links = Vec::new();
    for query in queries {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(text) = sources.get(query.file.as_str()) else {
            continue;
        };
        let (line, character) = lsp_position(text, query.start);
        let id = conn.request(
            "textDocument/definition",
            json!({
                "textDocument": { "uri": file_uri(&root.join(&query.file)) },
                "position": { "line": line, "character": character }
            }),
        )?;
        let Some(message) = conn.wait_id(id, cancel, Duration::from_secs(20)).ok() else {
            continue;
        };
        let Some(target) = first_location(message.get("result"), root) else {
            continue;
        };
        links.push(SemanticLink {
            file: query.file.clone(),
            start: query.start,
            end: query.end,
            target_file: target.0,
            target_line: target.1,
            target_name: query.name.clone(),
        });
    }
    let _ = conn.request("shutdown", json!(null));
    let _ = conn.notify("exit", json!(null));
    Ok(links)
}

impl Conn {
    fn request(&mut self, method: &str, params: Value) -> Result<i64, String> {
        let id = self.next;
        self.next += 1;
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))?;
        Ok(id)
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.send(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }))
    }

    fn send(&mut self, value: &Value) -> Result<(), String> {
        let body = serde_json::to_vec(value).map_err(|err| err.to_string())?;
        write!(self.stdin, "Content-Length: {}\r\n\r\n", body.len())
            .map_err(|err| err.to_string())?;
        self.stdin.write_all(&body).map_err(|err| err.to_string())?;
        self.stdin.flush().map_err(|err| err.to_string())
    }

    fn wait_id(&mut self, id: i64, cancel: &AtomicBool, budget: Duration) -> Result<Value, String> {
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            if cancel.load(Ordering::Relaxed) {
                return Err("Indexing cancelled.".to_owned());
            }
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(message) => {
                    self.note(&message);
                    if message.get("id").and_then(Value::as_i64) == Some(id) {
                        return Ok(message);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("rust-analyzer exited.".to_owned());
                }
            }
        }
        Err("rust-analyzer timed out.".to_owned())
    }

    fn drain(&mut self, budget: Duration) {
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            match self.rx.recv_timeout(Duration::from_millis(40)) {
                Ok(message) => self.note(&message),
                Err(mpsc::RecvTimeoutError::Timeout) => return,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn note(&mut self, message: &Value) {
        if message.get("method").and_then(Value::as_str) != Some("experimental/serverStatus") {
            return;
        }
        if message
            .pointer("/params/quiescent")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            self.quiescent = true;
        }
    }
}

fn read_messages(stdout: std::process::ChildStdout, tx: mpsc::Sender<Value>) {
    let mut reader = BufReader::new(stdout);
    loop {
        let Some(len) = read_length(&mut reader) else {
            return;
        };
        let mut buf = vec![0u8; len];
        if std::io::Read::read_exact(&mut reader, &mut buf).is_err() {
            return;
        }
        let Ok(value) = serde_json::from_slice(&buf) else {
            continue;
        };
        if tx.send(value).is_err() {
            return;
        }
    }
}

fn read_length(reader: &mut BufReader<std::process::ChildStdout>) -> Option<usize> {
    let mut len = None;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).ok()?;
        if read == 0 {
            return None;
        }
        if line == "\r\n" || line == "\n" {
            return len;
        }
        let trimmed = line.trim();
        if let Some(rest) = trimmed
            .strip_prefix("Content-Length:")
            .or_else(|| trimmed.strip_prefix("content-length:"))
        {
            len = rest.trim().parse().ok();
        }
    }
}

fn lsp_position(source: &str, byte: u32) -> (u32, u32) {
    let byte = usize::try_from(byte).unwrap_or(0).min(source.len());
    let mut line = 0u32;
    let mut line_start = 0usize;
    for (index, item) in source.bytes().enumerate() {
        if index >= byte {
            break;
        }
        if item == b'\n' {
            line += 1;
            line_start = index + 1;
        }
    }
    let col = source[line_start..byte].encode_utf16().count();
    (line, u32::try_from(col).unwrap_or(u32::MAX))
}

pub(crate) fn first_location(result: Option<&Value>, root: &Path) -> Option<(String, u32)> {
    let result = result?;
    if result.is_null() {
        return None;
    }
    let items: Vec<&Value> = if let Some(list) = result.as_array() {
        list.iter().collect()
    } else {
        vec![result]
    };
    for item in items {
        let Some(uri) = item
            .get("uri")
            .or_else(|| item.get("targetUri"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let Some(range) = item
            .get("range")
            .or_else(|| item.get("targetSelectionRange"))
            .or_else(|| item.get("targetRange"))
        else {
            continue;
        };
        let Some(line) = range.pointer("/start/line").and_then(Value::as_u64) else {
            continue;
        };
        let Some(rel) = rel_under(root, uri) else {
            continue;
        };
        let Some(target_line) = u32::try_from(line).ok() else {
            continue;
        };
        return Some((rel, target_line.saturating_add(1)));
    }
    None
}

fn rel_under(root: &Path, uri: &str) -> Option<String> {
    let path = uri_path(uri)?;
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let path = if path.exists() {
        path.canonicalize().unwrap_or(path)
    } else {
        path
    };
    let rel = path.strip_prefix(&root).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

fn uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let decoded = percent_decode(rest);
    Some(PathBuf::from(decoded))
}

fn file_uri(path: &Path) -> String {
    let text = path.to_string_lossy();
    let mut out = String::from("file://");
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::TrustChoice;
    use super::first_location;
    use super::load_trust_from;
    use super::store_trust_at;
    use serde_json::json;

    #[test]
    fn trust_choice_round_trips_and_ignores_a_different_root() {
        let dir = crate::test_support::TempDir::new("trust");
        let root = crate::test_support::TempDir::new("trust-root");
        let other = crate::test_support::TempDir::new("trust-other");
        assert_eq!(load_trust_from(&dir, &root), TrustChoice::Ask);
        store_trust_at(&dir, &root, TrustChoice::Syntax);
        assert_eq!(load_trust_from(&dir, &root), TrustChoice::Syntax);
        assert_eq!(load_trust_from(&dir, &other), TrustChoice::Ask);
        store_trust_at(&dir, &root, TrustChoice::Trusted);
        assert_eq!(load_trust_from(&dir, &root), TrustChoice::Trusted);
    }

    #[test]
    fn definition_result_keeps_a_file_inside_the_repo() {
        let root = crate::test_support::TempDir::new("loc-root");
        let uri = format!("file://{}/src/ui.rs", root.display());
        let result = json!({
            "uri": uri,
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } }
        });
        let (path, line) = first_location(Some(&result), &root).unwrap();
        assert_eq!(path, "src/ui.rs");
        assert_eq!(line, 1);
        let outside = json!({
            "uri": "file:///usr/lib/rustlib/src/lib.rs",
            "range": { "start": { "line": 3, "character": 0 }, "end": { "line": 3, "character": 1 } }
        });
        assert!(first_location(Some(&outside), &root).is_none());
    }
}
