//! A workspace session owns one offline container until the last hover client
//! disconnects. Only this background worker touches the engine.
use super::{
    Engine, MAX_INPUT, MAX_OUTPUT, ROOT, Runtime, TextFiles, checked_links, diagnostic, digest,
    exchange, failed_before_start, image, profile, registry, runtime, valid_workspace,
};
use crate::analysis::{
    AnalysisOutcome, AnalysisProgress, AnalysisQuery, AnalysisStage, Conn, Server, drive_conn,
    hover, read_frames,
};
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

type ResultPair = (AnalysisOutcome, Option<Arc<hover::Client>>);
const START_FAILED: &str =
    "Offline Rust worker failed to start. Check resource limits, Cargo.lock and workspace paths.";
const CLEANUP_FAILED: &str = "Could not confirm container cleanup. Check stopped containers.";

pub(crate) struct Container {
    runtime: Runtime,
    id: String,
}

impl Container {
    fn remove(&mut self) -> bool {
        let id = std::mem::take(&mut self.id);
        id.is_empty()
            || exchange(
                self.runtime
                    .command()
                    .args(["rm", "--force", "--volumes", &id]),
                vec![],
                128,
                30,
                &AtomicBool::new(false),
                &|_| {},
            )
            .is_some()
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        if !self.remove() {
            crate::diagnostics::event(
                crate::diagnostics::Level::Error,
                "rust-analyzer",
                "container_cleanup_failed",
            );
        }
    }
}

struct Session<'a> {
    files: &'a TextFiles,
    cargo: &'a TextFiles,
    cancel: &'a AtomicBool,
    log: &'a dyn Fn(&str),
}

pub(crate) fn rust_session(
    files: &TextFiles,
    cargo: &TextFiles,
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
    mut report: impl FnMut(AnalysisProgress),
    ready: impl FnOnce(Arc<hover::Client>),
) -> ResultPair {
    if cancel.load(Ordering::Relaxed) {
        return (AnalysisOutcome::Cancelled, None);
    }
    let session = Session {
        files,
        cargo,
        cancel,
        log,
    };
    let started = Instant::now();
    let result = session.connect().and_then(|mut server| {
        let inbox = hover::Inbox::new(files.to_vec());
        let mut publish = Some((ready, Arc::clone(&inbox.client)));
        let mut conn = connection(&mut server, inbox)?;
        let root = Path::new(ROOT);
        let analysis = Instant::now();
        let mut progress = |p: AnalysisProgress| {
            if p.stage == AnalysisStage::Querying
                && let Some((ready, client)) = publish.take()
            {
                ready(client);
            }
            report(p);
        };
        let outcome = server.during_indexing(cancel, Arc::clone(&conn.writing), || {
            drive_conn(&mut conn, root, files, queries, cancel, &mut progress)
        });
        let links = outcome.map_err(|_| "Offline rust-analyzer stopped or timed out.")?;
        let links = checked_links(links, files, queries).ok_or("Invalid workspace definition response.")?;
        conn.server = Some(server);
        let client = hover::start(conn, root.to_owned(), files)
            .ok_or("Cannot start the isolated hover worker.")?;
        let seconds = analysis.elapsed().as_secs_f32();
        let total = started.elapsed().as_secs_f32();
        log(&format!(
            "Rust workspace: {} source files, {} queries, {} resolved links, {seconds:.1}s analysis, {total:.1}s total.",
            files.len(), queries.len(), links.len()
        ));
        Ok((AnalysisOutcome::Ready(links), Some(client)))
    });
    if cancel.load(Ordering::Relaxed) {
        return (AnalysisOutcome::Cancelled, None);
    }
    result.unwrap_or_else(|e| {
        (
            AnalysisOutcome::Failed(format!("{e} Using syntax only.")),
            None,
        )
    })
}

impl Session<'_> {
    fn connect(&self) -> Result<Server, &'static str> {
        if !valid_workspace(self.files, self.cargo) {
            return Err(
                "Expected a root Cargo.toml or standalone Rust crate within the snapshot limits.",
            );
        }
        let input = serde_json::to_vec(&(self.files, self.cargo))
            .map_err(|_| "Cannot encode the workspace.")?;
        if input.len() > MAX_INPUT {
            return Err("Encoded workspace exceeds 32 MiB.");
        }
        let crates = self
            .cargo
            .iter()
            .find(|(p, _)| p == "Cargo.lock")
            .map(|(_, lock)| registry::coordinates(lock))
            .transpose()?
            .unwrap_or_default();
        if self.cargo.is_empty() {
            (self.log)(
                "No Cargo.toml. Analyzing a standalone crate without external dependencies.",
            );
        }
        for engine in [Engine::Podman, Engine::Docker] {
            let runtime = runtime::discover(engine, self.cancel, self.log)?;
            let image = image::workspace(&runtime, self.cancel, self.log, &crates)?;
            if let Some(server) = profile::with_profile(&runtime, self.log, |profile| {
                self.attach(&runtime, &image, profile, &input)
            })? {
                return Ok(server);
            }
            if runtime.engine == Engine::Docker || self.cancel.load(Ordering::Relaxed) {
                break;
            }
            (self.log)("Podman did not start. Trying local Docker with the same limits.");
        }
        Err(START_FAILED)
    }

    fn attach(
        &self,
        runtime: &Runtime,
        image: &str,
        profile: &Path,
        input: &[u8],
    ) -> Result<Option<Server>, &'static str> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err("Cancelled.");
        }
        (self.log)(
            "Creating read-only Rust workspace with seccomp, resource limits and no network.",
        );
        // The outer timeout bounds orphan lifetime even if the app crashes.
        let id = exchange(
            runtime.create_for(image, profile, "3600").arg("--lsp"),
            vec![],
            128,
            30,
            &AtomicBool::new(false),
            self.log,
        )
        .and_then(|b| String::from_utf8(b).ok())
        .ok_or("Cannot create the offline Rust worker.")?;
        let id = id.trim();
        if !digest(id) {
            return Err("Invalid container ID.");
        }
        let guard = Container {
            runtime: runtime.clone(),
            id: id.to_owned(),
        };
        let mut child = runtime
            .command()
            .args(["start", "-ai", id])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| START_FAILED)?;
        let Some(mut err) = child.stderr.take() else {
            return Err(START_FAILED);
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = err.by_ref().take(16384).read_to_end(&mut bytes);
            let _ = tx.send(diagnostic(&bytes));
            let _ = std::io::copy(&mut err, &mut std::io::sink());
        });
        let mut server = Server(child, Some(guard));
        (self.log)("Starting the offline Rust language server…");
        if handshake(&mut server, input, self.cancel) {
            return Ok(Some(server));
        }
        let _ = server.0.kill();
        let _ = server.0.wait();
        if let Ok(Some(hint)) = rx.recv_timeout(Duration::from_millis(250)) {
            (self.log)(hint);
        }
        let retry = !self.cancel.load(Ordering::Relaxed)
            && failed_before_start(runtime, id, self.cancel, self.log);
        if !server.1.as_mut().is_some_and(Container::remove) {
            return Err(CLEANUP_FAILED);
        }
        if retry { Ok(None) } else { Err(START_FAILED) }
    }
}

fn handshake(server: &mut Server, input: &[u8], cancel: &AtomicBool) -> bool {
    let (Some(mut stdin), Some(mut stdout)) = (server.0.stdin.take(), server.0.stdout.take())
    else {
        return false;
    };
    let Ok(size) = u32::try_from(input.len()) else {
        return false;
    };
    let input = input.to_vec();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reply = [0; 6];
        if stdin
            .write_all(&size.to_be_bytes())
            .and_then(|()| stdin.write_all(&input))
            .is_ok()
            && stdout.read_exact(&mut reply).is_ok()
            && &reply == b"READY\n"
        {
            let _ = tx.send((stdin, stdout));
        }
    });
    let deadline = Instant::now() + Duration::from_secs(90);
    while !cancel.load(Ordering::Relaxed) && Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok((stdin, stdout)) => {
                server.0.stdin = Some(stdin);
                server.0.stdout = Some(stdout);
                return true;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    false
}

fn connection(server: &mut Server, inbox: hover::Inbox) -> Result<Conn, &'static str> {
    let stdin = server.0.stdin.take().ok_or(START_FAILED)?;
    let stdout = server.0.stdout.take().ok_or(START_FAILED)?;
    let (tx, rx) = mpsc::sync_channel(2);
    std::thread::spawn(move || {
        read_frames(
            stdout,
            |message| tx.send(message).is_ok(),
            usize::try_from(MAX_OUTPUT).unwrap_or_default(),
        );
    });
    Ok(Conn {
        inbox: Some(inbox),
        server: None,
        writing: Arc::default(),
        stdin: Box::new(stdin),
        rx,
        next: 1,
        quiescent: false,
        stderr: Arc::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::isolated::valid_workspace;

    #[test]
    fn virtual_workspace_restricts_manifest_paths() {
        let files = vec![("nested/src/lib.rs".into(), "pub fn one(){}".into())];
        let mut cargo = vec![
            ("Cargo.toml".into(), "[workspace]".into()),
            ("nested/Cargo.toml".into(), "[package]".into()),
        ];
        assert!(valid_workspace(&files, &cargo));
        for bad in [
            "Cargo.toml",
            "/Cargo.toml",
            "../Cargo.toml",
            "nested/../Cargo.toml",
            ".cargo/config.toml",
            "nested/Cargo.lock",
            "nested/rust-toolchain.toml",
            "nested/src/lib.rs",
            "config.json",
        ] {
            cargo.push((bad.into(), String::new()));
            assert!(!valid_workspace(&files, &cargo), "{bad}");
            cargo.pop();
        }
    }

    #[test]
    fn oversized_worker_frames_stop_the_stream_before_a_following_reply() {
        let bytes = b"Content-Length: 9\r\n\r\n123456789Content-Length: 2\r\n\r\n{}";
        read_frames(&bytes[..], |_| panic!("accepted oversized response"), 8);
    }

    #[test]
    fn workspace_dependency_plan_can_read_real_lockfile() {
        let list = registry::coordinates(include_str!("../../../Cargo.lock")).unwrap();
        assert!(list.lines().any(|line| line.starts_with("serde ")));
        assert!(!list.contains("reviewable "));
    }

    const SOURCE: &str = "pub fn call() { let buffer = helper::make(); drop(buffer); }\n";
    type Files = Vec<(String, String)>;
    fn fixture() -> (Files, Files, [AnalysisQuery; 1]) {
        let files = vec![
            ("app/src/lib.rs".into(), SOURCE.into()),
            (
                "helper/src/lib.rs".into(),
                "pub fn make() -> itoa::Buffer { itoa::Buffer::new() }\n".into(),
            ),
        ];
        let cargo = vec![
            ("Cargo.toml".into(), "[workspace]\nmembers=['app','helper']\nresolver='2'\n".into()),
            ("app/Cargo.toml".into(), "[package]\nname='app'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nhelper={path='../helper'}\n".into()),
            ("helper/Cargo.toml".into(), "[package]\nname='helper'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nitoa='=1.0.18'\n".into()),
            ("Cargo.lock".into(), r#"version = 4
[[package]]
name = "app"
version = "0.1.0"
dependencies = ["helper"]
[[package]]
name = "helper"
version = "0.1.0"
dependencies = ["itoa"]
[[package]]
name = "itoa"
version = "1.0.18"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "8f42a60cbdf9a97f5d2305f08a87dc4e09308d1276d28c869c684d7777685682"
"#.into())
        ];
        let start = u32::try_from(SOURCE.find("make").unwrap()).unwrap();
        let queries = [AnalysisQuery {
            file: "app/src/lib.rs".into(),
            name: "make".into(),
            start,
            end: start + 4,
            macro_call: false,
        }];
        (files, cargo, queries)
    }

    fn check_session((outcome, client): ResultPair) {
        let AnalysisOutcome::Ready(links) = outcome else {
            panic!("{outcome:?}")
        };
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target_file, "helper/src/lib.rs");
        assert_eq!(links[0].target_line, 1);
        let client = client.unwrap();
        for _ in 0..2 {
            let (tx, rx) = mpsc::channel();
            let ticket = client
                .request("app/src/lib.rs", 0, 21, move || tx.send(()).unwrap())
                .unwrap();
            rx.recv_timeout(Duration::from_secs(40)).unwrap();
            let text = ticket.text().expect("missing hover");
            assert!(text.contains("Buffer"), "{text}");
            assert!(
                ticket
                    .info()
                    .unwrap()
                    .targets
                    .iter()
                    .any(|item| item.name == "Buffer" && item.external.is_some()),
                "missing registry source"
            );
        }
        if let Ok(worker) = Arc::try_unwrap(client) {
            worker.finish_benchmark();
        }
    }

    #[test]
    #[ignore = "requires a Linux container engine with enforceable limits and registry access"]
    fn container_workspace_resolves_dependency_types_after_indexing() {
        let (files, cargo, queries) = fixture();
        let cancel = AtomicBool::new(false);
        check_session(rust_session(
            &files,
            &cargo,
            &queries,
            &cancel,
            &|line| eprintln!("{line}"),
            |_| {},
            drop,
        ));
    }

    #[cfg(feature = "analysis-worker")]
    #[test]
    #[ignore = "requires rust-analyzer, rust-src and cached itoa 1.0.18"]
    fn staged_workspace_resolves_dependency_types_after_indexing() {
        let (files, cargo, queries) = fixture();
        let dir = crate::test_support::TempDir::new("cargo-stage");
        let root = dir.join("source");
        let mut staged = files.clone();
        staged.extend(cargo);
        super::super::stage(&root, &staged).unwrap();
        let mut client = None;
        let result = crate::analysis::index_with_rust_analyzer_with_progress(
            &root,
            &files,
            &queries,
            &AtomicBool::new(false),
            None,
            |_| {},
            |conn| client = hover::start(conn, root.clone(), &files),
        );
        check_session((result, client));
    }

    #[cfg(unix)]
    #[test]
    fn cli_handoff_preserves_first_frame_and_cleans_up_on_disconnect() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("docker");
        std::fs::write(
            &binary,
            r#"#!/bin/sh
set -eu
case "$3" in
create)
    case "$*" in *"--network=none"*"--lsp") printf '%064d\n' 7;; *) exit 7;; esac ;;
start)
    dd bs=1 count=4 of=header 2>/dev/null
    dd bs=1 count=2 of=body 2>/dev/null
    printf 'READY\nContent-Length: 8\r\n\r\n{"id":1}'
    exec cat >/dev/null ;;
rm)
    printf '%s' "$6" >removed ;;
*) exit 8 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
        let runtime = Runtime {
            engine: Engine::Docker,
            binary,
            endpoint: "unix:///test".into(),
            machine: None,
        };
        let cancel = AtomicBool::new(false);
        let session = Session {
            files: &[],
            cargo: &[],
            cancel: &cancel,
            log: &|_| {},
        };
        let mut server = session
            .attach(&runtime, "worker", Path::new("policy"), b"[]")
            .unwrap()
            .unwrap();
        let mut conn = connection(&mut server, hover::Inbox::new(Vec::new())).unwrap();
        conn.server = Some(server);
        assert_eq!(
            conn.rx.recv_timeout(Duration::from_secs(2)).unwrap()["id"],
            1
        );
        assert_eq!(
            std::fs::read(dir.path().join("header")).unwrap(),
            2u32.to_be_bytes()
        );
        assert_eq!(std::fs::read(dir.path().join("body")).unwrap(), b"[]");
        assert!(!dir.path().join("removed").exists());
        drop(conn);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("removed")).unwrap(),
            format!("{:064}", 7)
        );
    }
}
