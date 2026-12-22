/// Phase of `rust-analyzer` semantic indexing reported to the progress UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnalysisStage {
    Locating,
    Starting,
    LoadingWorkspace,
    Querying,
}

/// Which language server a progress snapshot belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum AnalyzerKind {
    Rust,
    Swift,
}

/// Snapshot of progress emitted by [`index_with_rust_analyzer_with_progress`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AnalysisProgress {
    pub(crate) stage: AnalysisStage,
    pub(crate) completed: usize,
    pub(crate) total: Option<usize>,
    pub(crate) analyzer: AnalyzerKind,
}

enum DriveError {
    Cancelled,
    Failed(String),
}

fn drive<F>(
    bin: &Path,
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    report: &mut F,
) -> Result<Vec<SemanticLink>, DriveError>
where
    F: FnMut(AnalysisProgress),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(DriveError::Cancelled);
    }
    let stderr_log = Arc::new(Mutex::new(String::new()));
    let mut child = Command::new(bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("CARGO_NET_OFFLINE", "true")
        .env_remove("RUSTUP_TOOLCHAIN")
        .current_dir(root)
        .spawn()
        .map_err(|err| DriveError::Failed(format!("Could not start rust-analyzer: {err}")))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| DriveError::Failed("rust-analyzer closed stdin".to_owned()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| DriveError::Failed("rust-analyzer closed stdout".to_owned()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| DriveError::Failed("rust-analyzer closed stderr".to_owned()))?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || read_messages(stdout, &tx));
    let log = Arc::clone(&stderr_log);
    std::thread::spawn(move || collect_stderr(stderr, &log));
    let mut conn = Conn {
        child,
        stdin,
        rx,
        next: 1,
        quiescent: false,
        analyzer: isolated::snapshot_kind(files),
        stderr: stderr_log,
    };
    let result = drive_conn(&mut conn, root, files, queries, cancel, report);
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
    analyzer: AnalyzerKind,
    stderr: Arc<Mutex<String>>,
}

fn drive_conn<F>(
    conn: &mut Conn,
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    report: &mut F,
) -> Result<Vec<SemanticLink>, DriveError>
where
    F: FnMut(AnalysisProgress),
{
    initialize_server(conn, root, cancel)?;
    let sources: std::collections::HashMap<&str, &str> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    open_query_documents(conn, root, &sources, queries, cancel)?;
    report(AnalysisProgress {
        stage: AnalysisStage::LoadingWorkspace,
        completed: 0,
        total: None,
        analyzer: conn.analyzer,
    });
    // Only rust-analyzer sends experimental/serverStatus. SourceKit uses
    // our static compilation database without background indexing.
    if conn.analyzer == AnalyzerKind::Rust {
        wait_quiescent(conn, cancel)?;
    }
    let links = query_definitions(conn, root, &sources, queries, cancel, report)?;
    let _ = conn.request("shutdown", &json!(null));
    let _ = conn.notify("exit", &json!(null));
    Ok(links)
}

fn initialize_server(conn: &mut Conn, root: &Path, cancel: &AtomicBool) -> Result<(), DriveError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(DriveError::Cancelled);
    }
    let root_uri = file_uri(root).map_err(DriveError::Failed)?;
    let folder_name = root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("project");
    let mut params = json!({
        "processId": std::process::id(),
        "rootUri": root_uri,
        "workspaceFolders": [{ "uri": root_uri, "name": folder_name }],
        "capabilities": {},
        "initializationOptions": {"backgroundIndexing": false}
    });
    if conn.analyzer == AnalyzerKind::Rust {
        // Opt in to experimental/serverStatus so the wait ends when loading finishes.
        params["capabilities"] = json!({"experimental": {"serverStatusNotification": true}});
        params["initializationOptions"] = json!({
            "checkOnSave": false,
            "diagnostics": { "enable": false },
            "cachePriming": { "enable": false },
            "cargo": {
                "features": "all",
                "buildScripts": { "enable": false },
                "extraArgs": ["--offline"]
            },
            "procMacro": { "enable": false }
        });
    }
    conn.request("initialize", &params)
        .map_err(DriveError::Failed)?;
    let init = conn.wait_id(1, cancel, Duration::from_secs(30))?;
    if init.get("error").is_some() {
        return Err(DriveError::Failed(
            "rust-analyzer rejected initialization.".to_owned(),
        ));
    }
    conn.notify("initialized", &json!({}))
        .map_err(DriveError::Failed)
}

fn open_query_documents(
    conn: &mut Conn,
    root: &Path,
    sources: &std::collections::HashMap<&str, &str>,
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
) -> Result<(), DriveError> {
    let mut opened = std::collections::HashSet::new();
    for query in queries {
        if cancel.load(Ordering::Relaxed) {
            return Err(DriveError::Cancelled);
        }
        if !opened.insert(query.file.as_str()) {
            continue;
        }
        let Some(text) = sources.get(query.file.as_str()) else {
            continue;
        };
        let path = root.join(&query.file);
        let uri = file_uri(&path).map_err(DriveError::Failed)?;
        conn.notify(
            "textDocument/didOpen",
            &json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": if conn.analyzer == AnalyzerKind::Swift { "swift" } else { "rust" },
                    "version": 1,
                    "text": text,
                }
            }),
        )
        .map_err(DriveError::Failed)?;
    }
    Ok(())
}

fn wait_quiescent(conn: &mut Conn, cancel: &AtomicBool) -> Result<(), DriveError> {
    // `quiescent` flips when project load finishes. The deadline covers a
    // server that never sends experimental/serverStatus.
    let deadline = Instant::now() + Duration::from_secs(45);
    while !conn.quiescent && Instant::now() < deadline {
        if cancel.load(Ordering::Relaxed) {
            return Err(DriveError::Cancelled);
        }
        if !conn.drain(Duration::from_millis(200)) {
            return Err(DriveError::Failed(exited_message(&stderr_text(
                &conn.stderr,
            ))));
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(DriveError::Cancelled);
    }
    Ok(())
}

fn query_definitions<F>(
    conn: &mut Conn,
    root: &Path,
    sources: &std::collections::HashMap<&str, &str>,
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    report: &mut F,
) -> Result<Vec<SemanticLink>, DriveError>
where
    F: FnMut(AnalysisProgress),
{
    const PROGRESS_QUERY_STRIDE: usize = 16;
    let total = queries.len();
    report(AnalysisProgress {
        stage: AnalysisStage::Querying,
        completed: 0,
        total: Some(total),
        analyzer: conn.analyzer,
    });
    let mut links = Vec::new();
    let mut last_report = Instant::now();
    for (index, query) in queries.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(DriveError::Cancelled);
        }
        let completed = index + 1;
        if let Some(text) = sources.get(query.file.as_str()) {
            let (line, character) = lsp_position(text, query.start);
            let uri = file_uri(&root.join(&query.file)).map_err(DriveError::Failed)?;
            let id = conn
                .request(
                    if query.macro_call {
                        "textDocument/prepareCallHierarchy"
                    } else {
                        "textDocument/definition"
                    },
                    &json!({
                        "textDocument": { "uri": uri },
                        "position": { "line": line, "character": character }
                    }),
                )
                .map_err(DriveError::Failed)?;
            let message = match conn.wait_id(id, cancel, Duration::from_secs(20)) {
                Ok(message) => Some(message),
                Err(DriveError::Cancelled) => return Err(DriveError::Cancelled),
                Err(DriveError::Failed(_)) => None,
            };
            if conn.analyzer == AnalyzerKind::Swift
                && message.as_ref().is_none_or(|m| m.get("error").is_some())
            {
                return Err(DriveError::Failed(
                    "SourceKit-LSP definition query failed.".into(),
                ));
            }
            if let Some(target) = message
                .as_ref()
                .and_then(|msg| query_location(query, msg.get("result"), root))
            {
                links.push(SemanticLink {
                    file: query.file.clone(),
                    start: query.start,
                    end: query.end,
                    target_file: target.0,
                    target_line: target.1,
                    target_name: query.name.clone(),
                });
            }
        }
        if completed.is_multiple_of(PROGRESS_QUERY_STRIDE)
            || completed == total
            || last_report.elapsed().as_millis() >= 50
        {
            last_report = Instant::now();
            report(AnalysisProgress {
                stage: AnalysisStage::Querying,
                completed,
                total: Some(total),
                analyzer: conn.analyzer,
            });
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(DriveError::Cancelled);
    }
    Ok(links)
}

impl Conn {
    fn request(&mut self, method: &str, params: &Value) -> Result<i64, String> {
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

    fn notify(&mut self, method: &str, params: &Value) -> Result<(), String> {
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

    fn wait_id(
        &mut self,
        id: i64,
        cancel: &AtomicBool,
        budget: Duration,
    ) -> Result<Value, DriveError> {
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            if cancel.load(Ordering::Relaxed) {
                return Err(DriveError::Cancelled);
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
                    return Err(DriveError::Failed(exited_message(&stderr_text(
                        &self.stderr,
                    ))));
                }
            }
        }
        Err(DriveError::Failed("rust-analyzer timed out.".to_owned()))
    }

    /// `false` means stdout closed. The caller must not keep polling until the deadline.
    fn drain(&mut self, budget: Duration) -> bool {
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            match self.rx.recv_timeout(Duration::from_millis(40)) {
                Ok(message) => self.note(&message),
                Err(mpsc::RecvTimeoutError::Timeout) => return true,
                Err(mpsc::RecvTimeoutError::Disconnected) => return false,
            }
        }
        true
    }

    fn note(&mut self, message: &Value) {
        if message.get("method").and_then(Value::as_str) != Some("experimental/serverStatus") {
            return;
        }
        if let Some(quiescent) = message
            .pointer("/params/quiescent")
            .and_then(Value::as_bool)
        {
            self.quiescent = quiescent;
        }
    }
}

fn collect_stderr(stderr: ChildStderr, log: &Arc<Mutex<String>>) {
    let mut reader = BufReader::new(stderr);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let mut guard = log
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                remember_stderr(&mut guard, &line);
            }
        }
    }
}

fn remember_stderr(buf: &mut String, line: &str) {
    const CAP: usize = 4000;
    if buf.len() >= CAP {
        return;
    }
    let room = CAP - buf.len();
    if line.len() <= room {
        buf.push_str(line);
        return;
    }
    let mut end = room;
    while end > 0 && !line.is_char_boundary(end) {
        end -= 1;
    }
    buf.push_str(&line[..end]);
}

fn stderr_text(log: &Mutex<String>) -> String {
    std::thread::sleep(Duration::from_millis(50));
    log.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn read_messages(stdout: std::process::ChildStdout, tx: &mpsc::Sender<Value>) {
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

pub(crate) fn lsp_position(source: &str, byte: u32) -> (u32, u32) {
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

// Ask at the argument itself: rust-analyzer descends through macro expansions
// here. Its incomingCalls list also contains non-call uses of the function.
fn query_location(
    query: &AnalysisQuery,
    result: Option<&Value>,
    root: &Path,
) -> Option<(String, u32)> {
    if !query.macro_call {
        return first_location(result, root);
    }
    let [item] = result?.as_array()?.as_slice() else {
        return None;
    };
    // LSP Method or Function. The enclosing range can begin on an attribute.
    if !matches!(item.get("kind")?.as_u64()?, 6 | 12) || item.get("name")?.as_str()? != query.name {
        return None;
    }
    first_location(
        Some(&json!({"uri":item.get("uri")?, "range":item.get("selectionRange")?})),
        root,
    )
}

/// Both analyzers require one unambiguous definition. Check cardinality
/// before projecting to a line, since two declarations can share a line.
pub(crate) fn first_location(result: Option<&Value>, root: &Path) -> Option<(String, u32)> {
    let item = match result? {
        Value::Array(items) => {
            let [only] = items.as_slice() else {
                return None;
            };
            only
        }
        single => single,
    };
    let uri = item
        .get("uri")
        .or_else(|| item.get("targetUri"))?
        .as_str()?;
    let range = item
        .get("range")
        .or_else(|| item.get("targetSelectionRange"))
        .or_else(|| item.get("targetRange"))?;
    let line = u32::try_from(range.pointer("/start/line")?.as_u64()?).ok()?;
    let path = rel_under(root, uri)?;
    if !crate::worktree::safe_rel(&path) {
        return None;
    }
    Some((path, line.checked_add(1)?))
}

fn rel_under(root: &Path, uri: &str) -> Option<String> {
    let path = uri_path(uri)?;
    relative_to(root, &path).or_else(|| {
        let canon = root.canonicalize().ok()?;
        relative_to(&canon, &path).or_else(|| {
            let canon_path = path.canonicalize().ok()?;
            relative_to(&canon, &canon_path)
        })
    })
}

fn relative_to(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

fn uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let decoded = percent_decode(rest);
    let path = if let Some(windows) = windows_drive_path(&decoded) {
        windows
    } else {
        decoded
    };
    Some(PathBuf::from(path))
}

/// `/C:/repo/src` from a `file:///C:/repo/src` URI, after `file://` is removed.
fn windows_drive_path(decoded: &str) -> Option<String> {
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        return Some(decoded[1..].to_owned());
    }
    None
}

pub(crate) fn file_uri(path: &Path) -> Result<String, String> {
    let text = path.to_str().ok_or_else(|| {
        format!(
            "rust-analyzer cannot open {}. The path is not UTF-8.",
            path.display()
        )
    })?;
    Ok(file_uri_from_absolute(text))
}

/// `file:///` URI. Windows drive paths keep the colon and use forward slashes.
/// `\\?\C:\repo` becomes `file:///C:/repo`, which is the form rust-analyzer accepts.
pub(crate) fn file_uri_from_absolute(path: &str) -> String {
    let mut slash = path.replace('\\', "/");
    if let Some(rest) = slash.strip_prefix("//?/") {
        slash = rest.to_owned();
        if let Some(unc) = slash.strip_prefix("UNC/") {
            slash = format!("//{unc}");
        }
    }
    let bytes = slash.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        slash.insert(0, '/');
    }
    let prefix = if slash.starts_with("//") {
        "file:"
    } else {
        "file://"
    };
    let mut out = String::from(prefix);
    for byte in slash.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => {
                out.push(char::from(byte));
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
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
