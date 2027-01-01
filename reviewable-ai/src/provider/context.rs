//! Context estimates for Ask AI. Do not probe arbitrary gateways or send credentials.
use super::{ApiModelConfig, Protocol, Result, checked, client, json_body, run};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const FALLBACK: u32 = 8192;
/// Prepare a request-local target. Leave the saved model and raw requests unchanged.
///
/// # Errors
/// Returns a safe error if cancelled or the configured output leaves no input space.
pub fn prepare(target: &mut ApiModelConfig, cancel: &AtomicBool) -> Result<()> {
    if target.context_tokens.is_none()
        && target.protocol == Protocol::ChatCompletions
        && target.api_root == "http://127.0.0.1:11434/v1"
    {
        target.context_tokens = run(cancel, async {
            let req = client()?
                .get("http://127.0.0.1:11434/api/ps")
                .timeout(Duration::from_secs(2));
            let data = json_body(checked(req).await?).await?;
            Ok(active_window(&data, &target.provider_model_id))
        })
        .ok()
        .flatten();
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled");
    }
    let window = *target.context_tokens.get_or_insert(FALLBACK);
    target.limit.get_or_insert((window / 4).min(4096));
    if input_budget(target) < 512 {
        return Err("Output limit leaves too little context. Check Generation options.");
    }
    Ok(())
}

fn active_window(data: &serde_json::Value, name: &str) -> Option<u32> {
    let models = data["models"].as_array()?;
    let model = models.iter().find(|m| {
        ["name", "model"].iter().any(|field| {
            m[*field]
                .as_str()
                .is_some_and(|id| id == name || id.strip_suffix(":latest") == Some(name))
        })
    })?;
    u32::try_from(model["context_length"].as_u64()?)
        .ok()
        .filter(|v| *v > 0)
}

/// Conservative byte budget for text and schemas. Allow one token per UTF-8 byte
/// and leave space for the chat template as well as generated tokens.
pub fn input_budget(target: &ApiModelConfig) -> usize {
    window_budget(target.context_tokens.unwrap_or(FALLBACK), target.limit)
}

/// Byte allowance for an API or CLI model with the given token window.
pub fn window_budget(window: u32, limit: Option<u32>) -> usize {
    let output = limit.unwrap_or((window / 4).min(4096));
    usize::try_from(window.saturating_sub(output).saturating_sub(256))
        .unwrap_or_default()
        .min(64 * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn use_only_the_matching_loaded_context() {
        let data = serde_json::json!({"models":[{"name":"other","context_length":65536},{"model":"qwen2.5:latest","context_length":4096}]});
        assert_eq!(active_window(&data, "qwen2.5"), Some(4096));
        assert_eq!(active_window(&data, "qwen2.5:7b"), None);
    }
}
