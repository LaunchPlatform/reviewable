//! Standard stdio servers for trusted, checkout-compatible language inputs.
//! The definition pump and the hover worker take turns owning one connection.
use super::{
    AnalysisOutcome, AnalysisProgress, AnalysisQuery, AnalysisStage, AnalyzerKind, Conn,
    DriveError, Server, file_uri,
};
use crate::analysis::Encoding;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

pub(super) fn document_language(path: &str) -> &'static str {
    match Path::new(path).extension().and_then(|s| s.to_str()) {
        Some("jsx") => "javascriptreact",
        Some("tsx") => "typescriptreact",
        _ => reviewable_model::for_path(Path::new(path)).map_or("", |lang| lang.id()),
    }
}

// Resolve the command on the host before setting the child's working directory.
// Never search a checkout or a relative PATH entry for an executable.
fn executable(root: &Path, kind: AnalyzerKind) -> Option<PathBuf> {
    let name = kind.server();
    let paths = std::env::var_os("PATH")?;
    let root = root.canonicalize().ok()?;
    let suffixes: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd"]
    } else {
        &[""]
    };
    std::env::split_paths(&paths)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| {
            suffixes
                .iter()
                .map(move |suffix| dir.join(format!("{name}{suffix}")))
        })
        .find(|path| path.is_file() && path.canonicalize().is_ok_and(|p| !p.starts_with(&root)))
}

fn java_settings() -> Value {
    json!({"java":{"import":{"gradle":{"enabled":false},"maven":{"enabled":false}},
        "autobuild":{"enabled":false},"configuration":{"updateBuildConfiguration":"disabled"}}})
}

fn launch(root: &Path, kind: AnalyzerKind) -> Result<Conn, DriveError> {
    let fail = || {
        DriveError::Failed(format!(
            "Could not start {}. Using syntax only for this language.",
            kind.server()
        ))
    };
    let mut command = Command::new(executable(root, kind).ok_or_else(fail)?);
    let mut data = None;
    match kind {
        AnalyzerKind::Clang => {
            command.args([
                "--background-index=false",
                "--clang-tidy=false",
                "--enable-config=false",
            ]);
        }
        AnalyzerKind::CSharp => {
            // Keep generated AssemblyInfo.cs and MSBuild intermediates outside
            // the reviewed checkout. Never weaken snapshot verification.
            let dir = tempfile::tempdir().map_err(|_| fail())?;
            command.env("ArtifactsPath", dir.path());
            data = Some(dir);
        }
        AnalyzerKind::Kotlin => {}
        AnalyzerKind::Ruby => {
            // Skip the launcher's bundle composition in the checkout. Only
            // use dependencies that have already been prepared by the user.
            let mut gemfile = root.join("Gemfile");
            if !gemfile.is_file() {
                let dir = tempfile::tempdir().map_err(|_| fail())?;
                gemfile = dir.path().join("Gemfile");
                std::fs::write(&gemfile, "").map_err(|_| fail())?;
                data = Some(dir);
            }
            command.env("BUNDLE_GEMFILE", gemfile);
        }
        AnalyzerKind::Java => {
            let dir = tempfile::tempdir().map_err(|_| fail())?;
            command.arg("-data").arg(dir.path());
            data = Some(dir);
        }
        AnalyzerKind::Go => {
            command
                .arg("serve")
                .env("GOPROXY", "off")
                .env("GOTOOLCHAIN", "local")
                .env("GOPACKAGESDRIVER", "off");
        }
        AnalyzerKind::Script | AnalyzerKind::Python => {
            command.arg("--stdio");
        }
        _ => return Err(fail()),
    }
    let mut server = Server(
        command
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| fail())?,
    );
    let stdin = server.0.stdin.take().ok_or_else(fail)?;
    let stdout = server.0.stdout.take().ok_or_else(fail)?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || super::read_messages(stdout, &tx));
    Ok(Conn {
        kind,
        supports_type: false,
        encoding: Encoding::Utf16,
        _data: data,
        server: Some(server),
        stdin: Box::new(stdin),
        rx,
        next: 1,
        deferred: std::collections::BTreeMap::new(),
        quiescent: false,
        rust: crate::analysis::recovery::CargoWorkspace::default(),
        writing: Arc::default(),
        inbox: None,
        snapshot: None,
        stderr: Arc::new(Mutex::new(String::new())),
    })
}

#[derive(Debug, PartialEq, Eq)]
struct Features {
    definitions: bool,
    hover: bool,
    symbols: bool,
}

fn advertised(value: &Value) -> bool {
    value == true || value.is_object()
}

impl Conn {
    pub(crate) fn from_sourcekit(
        server: Server,
        stdin: std::process::ChildStdin,
        rx: mpsc::Receiver<Value>,
        next: i64,
        stderr: Arc<Mutex<String>>,
    ) -> Self {
        Self {
            kind: AnalyzerKind::Swift,
            supports_type: false,
            encoding: Encoding::Utf16,
            _data: None,
            server: Some(server),
            stdin: Box::new(stdin),
            rx,
            next,
            deferred: std::collections::BTreeMap::new(),
            quiescent: true,
            rust: crate::analysis::recovery::CargoWorkspace::default(),
            writing: Arc::default(),
            inbox: None,
            snapshot: None,
            stderr,
        }
    }

    pub(super) fn handle_service_message(&mut self, message: &Value) {
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return;
        };
        if method == "language/status"
            && message.pointer("/params/type").and_then(Value::as_str) == Some("ServiceReady")
        {
            self.quiescent = true;
        }
        let Some(id) = message.get("id") else { return };
        let result = match method {
            "workspace/configuration" => {
                let settings = if self.kind == AnalyzerKind::Java {
                    java_settings()
                } else {
                    json!({})
                };
                let items = message.pointer("/params/items").and_then(Value::as_array);
                Value::Array(
                    items
                        .into_iter()
                        .flatten()
                        .map(|item| {
                            let section = item["section"].as_str().unwrap_or("");
                            if section.is_empty() {
                                return settings.clone();
                            }
                            section
                                .split('.')
                                .try_fold(&settings, |value, key| value.get(key))
                                .cloned()
                                .unwrap_or_else(|| json!({}))
                        })
                        .collect(),
                )
            }
            "window/workDoneProgress/create"
            | "client/registerCapability"
            | "client/unregisterCapability"
            | "window/showMessageRequest" => Value::Null,
            _ => {
                let _=self.send(&json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unsupported method"}}));
                return;
            }
        };
        let _ = self.send(&json!({"jsonrpc":"2.0","id":id,"result":result}));
    }

    fn initialize_service(
        &mut self,
        root: &Path,
        cancel: &AtomicBool,
    ) -> Result<Features, DriveError> {
        let uri = file_uri(root).map_err(DriveError::Failed)?;
        let options = match self.kind {
            AnalyzerKind::Java => json!({"settings":java_settings()}),
            AnalyzerKind::Script => {
                let mut options = json!({"disableAutomaticTypingAcquisition":true});
                if let Some(path) = std::env::var_os("REVIEWABLE_TSSERVER")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                {
                    options["tsserver"] = json!({"path":path});
                }
                options
            }
            _ => json!({}),
        };
        let encodings = if self.kind == AnalyzerKind::Ruby {
            json!(["utf-8", "utf-16"])
        } else {
            json!(["utf-16"])
        };
        let id = self
            .request(
                "initialize",
                &json!({
                    "processId":std::process::id(),"rootUri":uri,
                    "workspaceFolders":[{"uri":uri,"name":"reviewable"}],
                    "capabilities":{"general":{"positionEncodings":encodings},
                     "textDocument":{"hover":{"contentFormat":["markdown","plaintext"]},
                        "definition":{"linkSupport":true},"typeDefinition":{"linkSupport":true}}},
                    "initializationOptions":options
                }),
            )
            .map_err(DriveError::Failed)?;
        let init = self.wait_id(id, cancel, Duration::from_secs(60))?;
        let caps = &init["result"]["capabilities"];
        let encoding = caps["positionEncoding"].as_str().unwrap_or("utf-16");
        if !caps.is_object()
            || !encodings
                .as_array()
                .is_some_and(|items| items.iter().any(|v| v == encoding))
        {
            return Err(DriveError::Failed(format!(
                "{} could not agree on a position encoding.",
                self.kind.server()
            )));
        }
        self.encoding = if encoding == "utf-8" {
            Encoding::Utf8
        } else {
            Encoding::Utf16
        };
        let features = Features {
            definitions: advertised(&caps["definitionProvider"]),
            hover: advertised(&caps["hoverProvider"]),
            symbols: advertised(&caps["documentSymbolProvider"]),
        };
        if !features.definitions && !features.hover {
            return Err(DriveError::Failed(format!(
                "{} provides neither navigation nor hover.",
                self.kind.server()
            )));
        }
        self.supports_type = advertised(&caps["typeDefinitionProvider"]);
        self.notify("initialized", &json!({}))
            .map_err(DriveError::Failed)?;
        if self.kind == AnalyzerKind::Java {
            let until = Instant::now() + Duration::from_secs(90);
            while !self.quiescent {
                if cancel.load(Ordering::Relaxed) {
                    return Err(DriveError::Cancelled);
                }
                if Instant::now() >= until || !self.drain(Duration::from_millis(100)) {
                    return Err(DriveError::Failed("jdtls did not finish loading.".into()));
                }
            }
        }
        Ok(features)
    }
}

pub(super) fn index(
    kind: AnalyzerKind,
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    mut report: impl FnMut(AnalysisProgress),
    connection: &mut Option<Conn>,
) -> AnalysisOutcome {
    let stage = |stage| AnalysisProgress {
        analyzer: kind,
        stage,
        total: None,
        completed: 0,
    };
    let root = super::analyzer_root(root);
    report(stage(AnalysisStage::Starting));
    let mut conn = match launch(&root, kind) {
        Ok(conn) => conn,
        Err(DriveError::Failed(err)) => return AnalysisOutcome::Failed(err),
        Err(DriveError::Cancelled) => return AnalysisOutcome::Cancelled,
    };
    let mut server = conn.server.take().expect("launched server");
    let result = server.during_indexing(cancel, Arc::clone(&conn.writing), || {
        report(stage(AnalysisStage::LoadingWorkspace));
        let features = conn.initialize_service(&root, cancel)?;
        let docs = super::open_documents(&mut conn, &root, files, cancel)?;
        if kind == AnalyzerKind::Ruby && features.definitions && features.symbols {
            // Ruby LSP indexes open documents during the document-symbol
            // request. Do this before resolving uses in other documents.
            for doc in docs.values() {
                if cancel.load(Ordering::Relaxed) {
                    return Err(DriveError::Cancelled);
                }
                let id = conn
                    .request(
                        "textDocument/documentSymbol",
                        &json!({"textDocument":{"uri":doc.uri}}),
                    )
                    .map_err(DriveError::Failed)?;
                conn.wait_id(id, cancel, Duration::from_secs(20))?;
            }
        }
        let links = if features.definitions {
            super::query_definitions(
                &mut conn,
                &root,
                &docs,
                queries,
                cancel,
                &mut report,
                (8, None),
            )?
        } else {
            Vec::new()
        };
        Ok((links, features.hover))
    });
    match result {
        Ok((links, hover)) => {
            if hover {
                conn.server = Some(server);
                *connection = Some(conn);
            } else {
                drop(server);
            }
            AnalysisOutcome::Ready(links)
        }
        Err(DriveError::Cancelled) => AnalysisOutcome::Cancelled,
        Err(DriveError::Failed(err)) => AnalysisOutcome::Failed(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> (Conn, mpsc::Sender<Value>) {
        let (tx, rx) = mpsc::channel();
        (
            Conn {
                kind: AnalyzerKind::Python,
                supports_type: false,
                encoding: Encoding::Utf16,
                inbox: None,
                server: None,
                _data: None,
                snapshot: None,
                writing: Arc::default(),
                stdin: Box::new(std::io::sink()),
                rx,
                next: 1,
                deferred: std::collections::BTreeMap::new(),
                quiescent: false,
                rust: crate::analysis::recovery::CargoWorkspace::default(),
                stderr: Arc::default(),
            },
            tx,
        )
    }

    #[test]
    fn capabilities_select_only_supported_requests() {
        for (definitions, hover) in [(true, false), (false, true), (false, false)] {
            let (mut conn, tx) = session();
            tx.send(json!({"id":1,"result":{"capabilities":{"definitionProvider": definitions,"hoverProvider":hover}}})).unwrap();
            let result = conn.initialize_service(&std::env::temp_dir(), &AtomicBool::default());
            assert_eq!(
                result.ok(),
                (definitions || hover).then_some(Features {
                    definitions,
                    hover,
                    symbols: false
                })
            );
        }
    }

    #[test]
    fn rejects_incompatible_positions_and_interrupted_initialization() {
        let root = std::env::temp_dir();
        let (mut conn, tx) = session();
        tx.send(json!({"id":1,"result":{"capabilities":{"positionEncoding":"utf-8"}}}))
            .unwrap();
        assert!(matches!(
            conn.initialize_service(&root, &AtomicBool::default()),
            Err(DriveError::Failed(_))
        ));
        assert!(matches!(
            conn.initialize_service(&root, &AtomicBool::new(true)),
            Err(DriveError::Cancelled)
        ));
        drop(tx);
        assert!(matches!(
            conn.initialize_service(&root, &AtomicBool::default()),
            Err(DriveError::Failed(_))
        ));
    }

    #[test]
    fn advertised_type_links_use_snapshot_text_and_ignore_server_requests_with_same_id() {
        let root = std::env::temp_dir();
        let (mut conn, tx) = session();
        tx.send(json!({"id":1,"method":"workspace/configuration","params":{"items":[{}]}}))
            .unwrap();
        tx.send(json!({"id":1,"result":{"capabilities":{"typeDefinitionProvider":{},"hoverProvider":true}}}))
            .unwrap();
        assert!(
            conn.initialize_service(&root, &AtomicBool::default())
                .is_ok()
        );
        let uri = file_uri(&root.join("main.py")).unwrap();
        let client = super::super::hover::start(
            conn,
            root,
            &[("main.py".into(), "class Box: pass\nx = Box()".into())],
        )
        .unwrap();
        let (wake, done) = mpsc::channel();
        let ticket = client
            .request("main.py", 1, 0, move || wake.send(()).unwrap())
            .unwrap();
        tx.send(json!({"id":2,"result":{"contents":{"kind":"plaintext","value":"x: Box"}}}))
            .unwrap();
        tx.send(
            json!({"id":3,"result":[{"targetUri":uri,"targetSelectionRange":{
            "start":{"line":0,"character":6},"end":{"line":0,"character":9}}}]}),
        )
        .unwrap();
        done.recv_timeout(Duration::from_secs(5)).unwrap();
        let info = ticket.info().unwrap();
        assert_eq!(info.targets.len(), 1);
        assert_eq!(info.targets[0].name, "Box");
        assert_eq!(info.targets[0].path, "main.py");
    }
}
