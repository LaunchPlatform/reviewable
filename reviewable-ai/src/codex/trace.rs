//! Opt-in dispatch diagnostics. Only literals and schema members can reach output.
use serde_json::Value;
use std::{io::Write, sync::OnceLock, time::Instant};

static SINK: OnceLock<fn(String)> = OnceLock::new();
static STDERR: OnceLock<bool> = OnceLock::new();

/// Install the process-wide consumer of sanitized Codex events before launching clients.
/// The callback runs on protocol workers and must return without blocking.
/// Returns false if another consumer was already installed.
#[must_use]
pub fn set_trace_sink(sink: fn(String)) -> bool {
    SINK.set(sink).is_ok()
}

fn stderr_enabled() -> bool {
    *STDERR
        .get_or_init(|| std::env::var_os("REVIEWABLE_CODEX_TRACE").as_deref() == Some("1".as_ref()))
}

fn emit(line: String) {
    if stderr_enabled() {
        let _ = writeln!(std::io::stderr(), "{line}");
    }
    if let Some(sink) = SINK.get() {
        sink(line);
    }
}

pub(crate) fn event(label: &'static str) {
    if let Some(start) = Trace::new().0 {
        emit(format!("codex +{}ms {label}", start.elapsed().as_millis()));
    }
}

/// Only fixed stage names and elapsed time cross the diagnostic boundary.
pub(crate) fn startup(stage: &'static str, elapsed: std::time::Duration) {
    if let Some(start) = Trace::new().0 {
        emit(format!(
            "codex +{}ms startup {stage} duration_ms={}",
            start.elapsed().as_millis(),
            elapsed.as_millis()
        ));
    }
}

pub(super) struct Trace(Option<Instant>);

fn known(name: &str) -> &'static str {
    include_str!("server-methods.txt")
        .lines()
        .find(|m| *m == name)
        .unwrap_or("unknown")
}

fn matches_id(actual: Option<&Value>, expected: Option<&str>) -> Option<bool> {
    Some(actual? == expected?)
}

// The transport denies server requests before adapter dispatch.
pub(crate) fn deny_request(value: &Value) {
    if let Some(start) = Trace::new().0 {
        let method = known(value["method"].as_str().unwrap_or_default());
        emit(format!(
            "codex +{}ms in request {method} reject",
            start.elapsed().as_millis()
        ));
    }
}

pub(crate) fn send_denial() {
    if let Some(start) = Trace::new().0 {
        emit(format!(
            "codex +{}ms out response code=-32601",
            start.elapsed().as_millis()
        ));
    }
}

impl Trace {
    pub(super) fn new() -> Self {
        static START: OnceLock<Instant> = OnceLock::new();
        Self((SINK.get().is_some() || stderr_enabled()).then(|| *START.get_or_init(Instant::now)))
    }

    pub(super) fn send(&self, method: &'static str) {
        if let Some(start) = self.0 {
            let kind = if method == "initialized" {
                "notification"
            } else {
                "request"
            };
            emit(format!(
                "codex +{}ms out {kind} {method}",
                start.elapsed().as_millis()
            ));
        }
    }

    pub(super) fn receive(
        &self,
        v: &Value,
        request: u64,
        thread: Option<&str>,
        turn: Option<&str>,
    ) -> Dispatch {
        let line = self.0.map(|start| {
            let id = v.get("id");
            let kind = match (id.is_some(),v.get("method").is_some()) {
                (true,true) => "request",
                (true,false) => "response",
                _ => "notification",
            };
            let method = v["method"].as_str().map_or("-", known);
            let p = &v["params"];
            let rpc = id.map(|i| i == request);
            let t = matches_id(p.get("threadId").or_else(||p["thread"].get("id")), thread);
            let actual_turn = p.get("turnId")
                .or_else(|| p["turn"].get("id"))
                .or_else(|| v["result"]["turn"].get("id"));
            let u = matches_id(actual_turn, turn);
            let code = v["error"]["code"].as_i64();
            let ms = start.elapsed().as_millis();
            format!("codex +{ms}ms in {kind} {method} rpc_match={rpc:?} thread_match={t:?} turn_match={u:?} code={code:?}")
        });
        Dispatch {
            line,
            decision: "reject",
        }
    }
}

// Early returns and failed validation via ? default to rejection.
pub(super) struct Dispatch {
    line: Option<String>,
    decision: &'static str,
}
impl Dispatch {
    pub(super) fn accept(mut self) {
        self.decision = "accept";
    }
    pub(super) fn ignore(mut self) {
        self.decision = "ignore";
    }
}
impl Drop for Dispatch {
    fn drop(&mut self) {
        if let Some(line) = &self.line {
            emit(format!("{line} {}", self.decision));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trace_never_formats_untrusted_wire_values() {
        let trace = Trace(Some(Instant::now()));
        let v = serde_json::json!({"method":"private/method","id":"private","error":{"code":-32602,"message":"private"},"params":{"threadId":"private","delta":"private"}});
        let event = trace.receive(&v, 1, Some("private"), None);
        let line = event.line.as_ref().unwrap();
        assert!(!line.contains("private"));
        assert!(line.contains("request unknown"));
        assert!(line.contains("-32602"));
        assert_eq!(
            known("thread/readState/changed"),
            "thread/readState/changed"
        );
    }
}
