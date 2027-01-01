//! Numeric usage reported by model providers. Never infer tokens from bytes.
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// Input usage for one response or an aggregate of complete reports.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputUsage {
    /// Total input tokens, including cached input.
    pub input: Option<u64>,
    /// Tokens read from a provider cache.
    pub cached: Option<u64>,
}

impl InputUsage {
    pub(crate) fn chat(usage: &Value) -> Self {
        Self {
            input: usage["prompt_tokens"].as_u64(),
            cached: usage["prompt_tokens_details"]["cached_tokens"].as_u64(),
        }
    }

    #[cfg(feature = "bedrock")]
    pub(crate) fn bedrock(usage: Option<&aws_sdk_bedrockruntime::types::TokenUsage>) -> Self {
        let Some(u) = usage else {
            return Self::default();
        };
        let cached = u
            .cache_read_input_tokens()
            .and_then(|v| u64::try_from(v).ok());
        let written = u
            .cache_write_input_tokens()
            .and_then(|v| u64::try_from(v).ok());
        Self {
            input: u64::try_from(u.input_tokens())
                .ok()
                .map(|n| n + cached.unwrap_or(0) + written.unwrap_or(0)),
            cached,
        }
    }
}

/// Request-local counter shared by the console and provider worker.
#[derive(Default, Clone, Debug)]
pub struct UsageLog(Arc<Mutex<Option<InputUsage>>>);

impl UsageLog {
    pub(crate) fn record(&self, usage: InputUsage) {
        if let Ok(mut total) = self.0.lock() {
            *total = Some(match *total {
                None => usage,
                Some(t) => InputUsage {
                    input: t.input.zip(usage.input).and_then(|(a, b)| a.checked_add(b)),
                    cached: t
                        .cached
                        .zip(usage.cached)
                        .and_then(|(a, b)| a.checked_add(b)),
                },
            });
        }
    }

    /// Omit a total when any response omitted that measurement.
    #[must_use]
    pub fn snapshot(&self) -> InputUsage {
        self.0.lock().ok().and_then(|t| *t).unwrap_or_default()
    }
}

#[test]
fn sums_tool_rounds_without_treating_missing_reports_as_zero() {
    let log = UsageLog::default();
    let data =
        serde_json::json!({"prompt_tokens":400,"prompt_tokens_details":{"cached_tokens":300}});
    log.record(InputUsage::chat(&data));
    log.record(InputUsage::chat(&data));
    assert_eq!(
        log.snapshot(),
        InputUsage {
            input: Some(800),
            cached: Some(600)
        }
    );
    log.record(InputUsage::chat(&serde_json::json!({"prompt_tokens":30})));
    assert_eq!(
        log.snapshot(),
        InputUsage {
            input: Some(830),
            cached: None
        }
    );
}
