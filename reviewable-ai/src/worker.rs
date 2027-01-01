//! One isolated CLI per sign-in. Call only from a dedicated synchronous worker.
//! A fresh home prevents reuse of user CLI routing, credentials and hooks.
//! This is transport isolation, not a sandbox for arbitrary executables.

use crate::{Agent, installation::Checkout};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::runtime::Runtime;

type Result<T> = std::result::Result<T, &'static str>;
const LAUNCH: &str = "Could not start an isolated agent.";
const STOPPED: &str = "Agent stopped unexpectedly.";
const INVALID: &str = "Invalid agent message.";
const LIMIT: &str = "Agent message limit exceeded.";
const CANCELLED: &str = "Cancelled";
const TIMEOUT: &str = "Agent timed out.";
const FRAME: usize = 1024 * 1024;
const LIFETIME: Duration = Duration::from_secs(120);

static HOMES: LazyLock<Arc<()>> = LazyLock::new(|| Arc::new(()));

/// Give detached protocol workers time to reap children and remove private
/// homes. Called only after closing connections and stopping the event loop.
pub fn wait_for_cleanup() {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Arc::strong_count(&HOMES) > 1 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A single session. The only output queue is a buffered OS pipe.
/// Drop on the worker thread to tear down the process group and private home.
pub struct Process {
    pub(crate) paths: Arc<SessionPaths>,
    runtime: Runtime,
    child: Child,
    #[cfg(windows)]
    job: Option<win32job::Job>,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    home: tempfile::TempDir,
    // Field order releases this only after the home is gone.
    _cleanup: Arc<()>,
    agent: Agent,
    pub(crate) authenticated: bool,
    pub(crate) acp_session: Option<String>,
    deadline: Instant,
    bytes_left: usize,
    denials_left: usize,
    failure: Option<&'static str>,
}

impl std::fmt::Debug for Process {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Process").finish_non_exhaustive()
    }
}

// Existing sessions also observe checkout changes during browser login,
// discovery and turns. Never run these filesystem checks on the UI thread.
pub(crate) struct SessionPaths {
    checkout: Checkout,
    entry: PathBuf,
    target: PathBuf,
    home: PathBuf,
    checked: AtomicU64,
    pub(crate) blocked: AtomicBool,
}

impl SessionPaths {
    pub(crate) fn changed(&self) -> bool {
        self.checked.load(Ordering::Acquire) != self.checkout.generation()
    }

    pub(crate) fn check(&self) -> Result<()> {
        while self.changed() {
            let generation = self.checkout.generation();
            if self
                .checkout
                .boundary()
                .and_then(|boundary| {
                    boundary.outside(&self.entry)?;
                    boundary.outside(&self.target)?;
                    boundary.outside(&self.home)
                })
                .is_err()
            {
                self.blocked.store(true, Ordering::Release);
                return Err(LAUNCH);
            }
            self.checked.store(generation, Ordering::Release);
        }
        if self.blocked.load(Ordering::Acquire) {
            Err(LAUNCH)
        } else {
            Ok(())
        }
    }
}

pub(crate) fn resolve(executable: &Path, checkout: &Checkout) -> Result<PathBuf> {
    if !executable.is_absolute()
        || executable
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(LAUNCH);
    }
    let boundary = checkout.boundary().map_err(|()| LAUNCH)?;
    let binary = executable.canonicalize().map_err(|_| LAUNCH)?;
    boundary.outside(executable).map_err(|()| LAUNCH)?;
    boundary.outside(&binary).map_err(|()| LAUNCH)?;
    if !binary.is_file() {
        return Err(LAUNCH);
    }
    #[cfg(unix)]
    check_installation(&binary)?;
    #[cfg(windows)]
    {
        use winapi_util::file::information;
        for path in [executable, &binary] {
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            {
                return Err(LAUNCH);
            }
        }
        let file = std::fs::File::open(&binary).map_err(|_| LAUNCH)?;
        if information(&file).map_err(|_| LAUNCH)?.number_of_links() != 1 {
            return Err("Choose a CLI without mutable hard links.");
        }
    }
    Ok(binary)
}

#[cfg(windows)]
fn windows_environment(command: &mut Command, home: &Path) -> Result<()> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(LAUNCH)?;
    command
        .creation_flags(CREATE_NO_WINDOW)
        .env("SystemRoot", &root)
        .env("WINDIR", &root)
        .env("PATH", root.join("System32"));
    for key in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"] {
        command.env(key, home);
    }
    Ok(())
}

// Codex checks for bwrap on PATH even when it ships its own copy.
// Nix links the resource to a separate bubblewrap package. Follow that link
// only within the store, without inheriting the caller's PATH.
#[cfg(not(windows))]
fn agent_path(agent: Agent, binary: &Path, store: &Path) -> std::ffi::OsString {
    const BASE: &str = "/usr/bin:/bin";
    if agent == Agent::Codex
        && let Some(package) = binary.parent().and_then(Path::parent)
        && package.parent() == Some(store)
        && binary == package.join("bin/codex")
    {
        let resource = package.join("codex-resources/bwrap");
        if let Ok(sandbox) = resource.canonicalize()
            && sandbox.is_file()
            && sandbox.starts_with(store)
            && sandbox.ends_with("bwrap")
            && let Some(dir) = sandbox.parent()
            && (sandbox == resource
                || (sandbox.ends_with("bin/bwrap")
                    && dir.parent().and_then(Path::parent) == Some(store)))
            && let Ok(path) = std::env::join_paths([dir, Path::new("/usr/bin"), Path::new("/bin")])
        {
            return path;
        }
    }
    BASE.into()
}

impl Process {
    /// Launch a caller-trusted vendor binary using fixed arguments. The caller must
    /// verify its provenance and supported version independently of the checkout.
    ///
    /// # Errors
    /// Refuses relative and repository-local executables and unsupported platforms.
    pub fn launch(
        agent: Agent,
        executable: &Path,
        repository: &Path,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::launch_checked(
            agent,
            executable,
            &Checkout::from(repository),
            cancel,
            None,
            |_| Ok(()),
        )
    }

    pub(crate) fn launch_checked(
        agent: Agent,
        executable: &Path,
        repository: &Checkout,
        cancel: &AtomicBool,
        auth: Option<&str>,
        verify: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<Self> {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED);
        }
        if !cfg!(any(unix, windows))
            || !executable.is_absolute()
            || tokio::runtime::Handle::try_current().is_ok()
        {
            return Err(LAUNCH);
        }
        let generation = repository.generation();
        let binary = resolve(executable, repository)?;
        // Ignore TMPDIR from the invoking environment. Never nest in a checkout.
        #[cfg(windows)]
        let temp = directories::BaseDirs::new()
            .ok_or(LAUNCH)?
            .data_local_dir()
            .to_owned();
        #[cfg(not(windows))]
        let temp = Path::new("/tmp").canonicalize().map_err(|_| LAUNCH)?;
        repository
            .boundary()
            .and_then(|b| b.outside(&temp))
            .map_err(|()| LAUNCH)?;
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let cleanup = Arc::clone(&HOMES);
        let home = builder
            .prefix("reviewable-agent-")
            .tempdir_in(temp)
            .map_err(|_| LAUNCH)?;
        let paths = Arc::new(SessionPaths {
            checkout: repository.clone(),
            entry: executable.into(),
            target: binary.clone(),
            home: home.path().into(),
            checked: AtomicU64::new(generation),
            blocked: AtomicBool::new(false),
        });
        paths.check()?;
        if let Some(auth) = auth {
            use std::io::Write;
            if agent != Agent::Codex {
                return Err(LAUNCH);
            }
            let mut file = tempfile::NamedTempFile::new_in(home.path()).map_err(|_| LAUNCH)?;
            file.write_all(auth.as_bytes()).map_err(|_| LAUNCH)?;
            file.persist_noclobber(home.path().join("auth.json"))
                .map_err(|_| LAUNCH)?;
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| LAUNCH)?;
        let mut command = Command::new(&binary);
        let args: &[&str] = match agent {
            Agent::Codex => &["app-server"],
            Agent::GrokBuild => {
                std::fs::write(home.path().join("reviewable.md"), crate::grok::PROFILE)
                    .map_err(|_| LAUNCH)?;
                &[
                    "agent",
                    "--no-leader",
                    "--agent-profile",
                    "reviewable.md",
                    "stdio",
                ]
            }
        };
        command
            .args(args)
            .current_dir(home.path())
            .env_clear()
            .env("HOME", home.path())
            .env("CODEX_HOME", home.path())
            .env("TMPDIR", home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        if agent == Agent::GrokBuild {
            // Explicit operator choice takes precedence over model-specific harnesses.
            command.env("GROK_AGENT", home.path().join("reviewable.md"));
        }
        #[cfg(unix)]
        command
            .process_group(0)
            .env("PATH", agent_path(agent, &binary, Path::new("/nix/store")));
        #[cfg(windows)]
        let job = {
            windows_environment(&mut command, home.path())?;
            let mut info = win32job::ExtendedLimitInfo::new();
            info.limit_kill_on_job_close();
            win32job::Job::create_with_limit_info(&info).map_err(|_| LAUNCH)?
        };
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED);
        }
        let mut child = {
            let _guard = runtime.enter();
            // Check the approved file after all potentially slow setup.
            verify(&binary)?;
            paths.check()?;
            if cancel.load(Ordering::Relaxed) {
                return Err(CANCELLED);
            }
            command.spawn().map_err(|_| LAUNCH)?
        };
        #[cfg(windows)]
        job.assign_process(child.raw_handle().ok_or(LAUNCH)?.addr().cast_signed())
            .map_err(|_| LAUNCH)?;
        let input = child.stdin.take().ok_or(LAUNCH)?;
        let output = BufReader::new(child.stdout.take().ok_or(LAUNCH)?);
        Ok(Self {
            paths,
            runtime,
            child,
            #[cfg(windows)]
            job: Some(job),
            input,
            output,
            home,
            _cleanup: cleanup,
            agent,
            authenticated: false,
            acp_session: None,
            deadline: Instant::now() + LIFETIME,
            bytes_left: 8 * FRAME,
            denials_left: 32,
            failure: None,
        })
    }

    // Reset per-attempt limits only after a successful previous exchange.
    pub(crate) fn begin_turn(&mut self) {
        self.deadline = Instant::now() + LIFETIME;
        self.bytes_left = 8 * FRAME;
        self.denials_left = 32;
    }

    /// Isolated working directory for session setup.
    pub fn directory(&self) -> &Path {
        self.home.path()
    }

    /// CLI used to construct this transport.
    pub fn agent(&self) -> Agent {
        self.agent
    }

    /// Write one bounded JSON object.
    ///
    /// # Errors
    /// An invalid frame, deadline, cancellation or pipe error ends the session.
    pub fn send(&mut self, message: &Value, cancel: &AtomicBool) -> Result<()> {
        let result = self.write(message, cancel);
        self.finish(result, cancel)
    }

    fn write(&mut self, message: &Value, cancel: &AtomicBool) -> Result<()> {
        self.ready(cancel)?;
        let frame = encode(message)?;
        self.charge(frame.len())?;
        let write = async { self.input.write_all(&frame).await.map_err(|_| STOPPED) };
        self.runtime
            .block_on(guarded(self.deadline, cancel, &self.paths, write))
    }

    /// Read a response or notification. Deny every inbound request, including
    /// tool and permission requests, without echoing arguments or trusting paths.
    ///
    /// # Errors
    /// Cancellation, EOF, malformed input or an exhausted budget ends the session.
    pub fn receive(&mut self, cancel: &AtomicBool) -> Result<Value> {
        let result = self.next_event(cancel);
        self.finish(result, cancel)
    }

    fn next_event(&mut self, cancel: &AtomicBool) -> Result<Value> {
        loop {
            self.ready(cancel)?;
            let read = read_frame(&mut self.output);
            let bytes = self
                .runtime
                .block_on(guarded(self.deadline, cancel, &self.paths, read))?;
            self.charge(bytes.len())?;
            let value: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
            validate(&value)?;
            if value.get("method").is_none() || value.get("id").is_none() {
                return Ok(value);
            }
            if self.agent == Agent::Codex {
                crate::codex::trace::deny_request(&value);
            }
            self.denials_left = self.denials_left.checked_sub(1).ok_or(LIMIT)?;
            let mut response = json!({
                "id": value["id"],
                "error":{"code":-32601, "message":"Client action denied"}
            });
            if value.get("jsonrpc").is_some() {
                response["jsonrpc"] = json!("2.0");
            }
            if self.agent == Agent::Codex {
                crate::codex::trace::send_denial();
            }
            self.write(&response, cancel)?;
        }
    }

    fn charge(&mut self, len: usize) -> Result<()> {
        self.bytes_left = self.bytes_left.checked_sub(len).ok_or(LIMIT)?;
        Ok(())
    }

    fn ready(&self, cancel: &AtomicBool) -> Result<()> {
        if let Some(reason) = self.failure {
            Err(reason)
        } else if cancel.load(Ordering::Relaxed) {
            Err(CANCELLED)
        } else if Instant::now() >= self.deadline {
            Err(TIMEOUT)
        } else {
            self.paths.check()
        }
    }

    fn finish<T>(&mut self, result: Result<T>, cancel: &AtomicBool) -> Result<T> {
        let result = self.ready(cancel).and(result);
        if let Err(reason) = result {
            if self.agent == Agent::Codex {
                crate::codex::trace::event(match reason {
                    INVALID => "transport invalid_frame",
                    TIMEOUT => "transport timeout",
                    CANCELLED => "transport cancelled",
                    LIMIT => "transport limit",
                    STOPPED => "transport stopped",
                    _ => "transport failed",
                });
            }
            self.failure = Some(reason);
            // Only cancellation leaves a final write available for the adapter's
            // protocol interrupt. A failed transport must not keep a child alive.
            if reason != CANCELLED {
                self.stop();
            }
        }
        result
    }

    /// Best-effort protocol interrupt even after cancellation. The adapter
    /// supplies only its own protocol’s login or turn cancellation message.
    pub fn interrupt(&mut self, message: &Value) {
        self.failure = Some(CANCELLED);
        if matches!(
            (self.agent, message["method"].as_str()),
            (
                Agent::Codex,
                Some("turn/interrupt" | "account/login/cancel")
            ) | (Agent::GrokBuild, Some("session/cancel"))
        ) && let Ok(frame) = encode(message)
        {
            self.runtime.block_on(async {
                let _ =
                    tokio::time::timeout(Duration::from_millis(100), self.input.write_all(&frame))
                        .await;
            });
        }
        self.stop();
    }

    fn stop(&mut self) {
        #[cfg(windows)]
        drop(self.job.take());
        if self.child.id().is_none() {
            return;
        }
        // Signal before waiting so the group leader's PID cannot be recycled.
        #[cfg(unix)]
        if let Some(group) = self
            .child
            .id()
            .and_then(|n| i32::try_from(n).ok())
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
        let _ = self.child.start_kill();
        self.runtime.block_on(async {
            let _ = tokio::time::timeout(Duration::from_secs(1), self.child.wait()).await;
        });
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(unix)]
pub(crate) fn check_installation(binary: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let uid = rustix::process::geteuid().as_raw();
    let system_uid = Path::new("/").metadata().map_err(|_| LAUNCH)?.uid();
    let mut linked = false;
    for path in binary.ancestors() {
        let entry = path.metadata().map_err(|_| LAUNCH)?;
        // Package stores may deduplicate root-owned, read-only executables.
        // For multiple names require system ownership up the entire tree.
        if entry.is_file() && entry.nlink() > 1 {
            linked = true;
        }
        if linked && (entry.uid() != 0 || (entry.is_file() && entry.mode() & 0o222 != 0)) {
            return Err("Choose a CLI without mutable hard links.");
        }
        if entry.is_dir() && entry.mode() & 0o1000 != 0 && entry.uid() == system_uid {
            continue;
        }
        if (entry.uid() != 0 && entry.uid() != uid && entry.uid() != system_uid)
            || entry.mode() & 0o022 != 0
        {
            return Err(LAUNCH);
        }
    }
    Ok(())
}

async fn guarded<T>(
    deadline: Instant,
    cancel: &AtomicBool,
    paths: &SessionPaths,
    io: impl Future<Output = Result<T>>,
) -> Result<T> {
    let stop = async {
        while !cancel.load(Ordering::Relaxed) {
            paths.check()?;
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        Err(CANCELLED)
    };
    tokio::select! {
        biased;
        reason = stop => reason,
        () = tokio::time::sleep_until(deadline.into()) => Err(TIMEOUT),
        result = io => result,
    }
}

fn encode(message: &Value) -> Result<Vec<u8>> {
    if !message.is_object() {
        return Err(INVALID);
    }
    let mut bytes = vec![0; FRAME];
    let mut output = bytes.as_mut_slice();
    serde_json::to_writer(&mut output, message).map_err(|_| LIMIT)?;
    let len = FRAME - output.len();
    if len == FRAME {
        return Err(LIMIT);
    }
    bytes.truncate(len);
    bytes.push(b'\n');
    Ok(bytes)
}

async fn read_frame(output: &mut BufReader<ChildStdout>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let limit = u64::try_from(FRAME).map_err(|_| LIMIT)?;
    output
        .take(limit)
        .read_until(b'\n', &mut bytes)
        .await
        .map_err(|_| STOPPED)?;
    if bytes.last() != Some(&b'\n') {
        return Err(if bytes.len() == FRAME { LIMIT } else { STOPPED });
    }
    Ok(bytes)
}

fn validate(value: &Value) -> Result<()> {
    if value.get("jsonrpc").is_some_and(|version| version != "2.0") {
        return Err(INVALID);
    }
    let id = value.get("id");
    if id
        .is_some_and(|id| !id.is_i64() && !id.is_u64() && id.as_str().is_none_or(|s| s.len() > 256))
    {
        return Err(INVALID);
    }
    if value
        .get("error")
        .is_some_and(|error| !error["code"].is_i64() || !error["message"].is_string())
    {
        return Err(INVALID);
    }
    // Some CLIs emit null for a method with no arguments.
    if value
        .get("params")
        .is_some_and(|params| !params.is_null() && !params.is_object() && !params.is_array())
    {
        return Err(INVALID);
    }
    let result = value.get("result").is_some();
    let error = value.get("error").is_some();
    match value.get("method") {
        Some(method) if !result && !error && method.as_str().is_some_and(|s| !s.is_empty()) => {
            Ok(())
        }
        None if id.is_some() && result != error => Ok(()),
        _ => Err(INVALID),
    }
}

#[cfg(all(test, unix))]
mod tests;

#[cfg(all(test, windows))]
#[test]
fn windows_cancel_during_verification_prevents_spawn() {
    let temp = tempfile::tempdir().unwrap();
    let exe = temp.path().join("codex.exe");
    std::fs::write(&exe, "invalid executable").unwrap();
    let cancel = AtomicBool::new(false);
    let result = Process::launch_checked(
        Agent::Codex,
        &exe,
        &Checkout::default(),
        &cancel,
        None,
        |_| {
            cancel.store(true, Ordering::Relaxed);
            Ok(())
        },
    );
    assert_eq!(result.unwrap_err(), CANCELLED);
}
