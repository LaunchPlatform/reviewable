//! Bounded, request-local tool exchange. Only the caller can execute a tool.
use super::{
    INVALID, REFUSED, Result, Target, answer, authorize, checked_with_hint, client, finish,
    json_body, payload, run,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

/// Maximum number of model calls per part, including the initial request.
pub const ROUNDS: usize = 4;
const LIMIT: &str = "Tool call limit reached. Try a smaller question.";
const REJECTED: &str = "Request rejected. Check the context size. If the model lacks function calling, turn off Use review tools in AI models.";
const BAD: &str =
    "Invalid function call. Check model support or turn off Use review tools in AI models.";

/// Saved preference for endpoints with native function calling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Mode {
    /// Ordinary text responses.
    Off,
    /// Native function calling. Migrate the former text fallback on load.
    #[default]
    #[serde(alias = "Json")]
    Native,
}

/// Host decision after validating a call.
#[derive(Debug)]
#[non_exhaustive]
pub enum Outcome {
    /// Return limited evidence to the same model.
    Evidence(String),
    /// Present a local proposal or diagram without another inference.
    Display(String),
}

/// A request's explicitly authorized capabilities.
pub trait Host {
    /// Chat Completions function definitions.
    fn definitions(&self) -> Vec<Value>;
    /// Validate the entire argument object before taking action.
    ///
    /// # Errors
    /// Reject unsupported calls and invalid arguments with a display-safe message.
    fn invoke(&mut self, name: &str, args: &Value, cancel: &AtomicBool) -> Result<Outcome>;
}

/// Build the actual first request, including the available functions.
pub fn initial(target: &Target, system: &str, prompt: &str, host: &impl Host) -> Value {
    let mut body = payload(target, system, prompt);
    if target.uses_tools() {
        body["tools"] = json!(host.definitions());
        body["parallel_tool_calls"] = json!(false);
    }
    body
}

/// The origin of a reply determines whether its structured content is actionable.
#[derive(Debug)]
#[non_exhaustive]
pub enum Reply {
    /// Plain assistant content.
    Text(String),
    /// Validated result produced by the local tool host.
    Display(String),
}

impl Reply {
    /// Text for rendering or console output.
    pub fn text(&self) -> &str {
        match self {
            Self::Text(s) | Self::Display(s) => s,
        }
    }
}

/// Run a bounded exchange. Call only on a background worker.
///
/// # Errors
/// Returns a static error on cancellation, transport or protocol failure.
pub fn exchange(
    target: &Target,
    session: Option<String>,
    system: &str,
    prompt: &str,
    host: &mut impl Host,
    cancel: &AtomicBool,
) -> Result<Reply> {
    if target.stream || !target.uses_tools() {
        return Err(BAD);
    }
    let key = super::validated_key(target, session, cancel)?;
    run(cancel, async {
        let mut body = initial(target, system, prompt, host);
        let mut ids = Vec::new();
        for round in 0..ROUNDS {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled");
            }
            let (call, prefix) = {
                let req = client()?
                    .post(format!("{}/chat/completions", target.root))
                    .json(&body);
                let data = json_body(
                    checked_with_hint(authorize(target, key.as_deref(), req)?, REJECTED).await?,
                )
                .await?;
                let choice = &data["choices"][0];
                let calls = &choice["message"]["tool_calls"];
                if calls.is_null() || calls.as_array().is_some_and(Vec::is_empty) {
                    return answer(target.protocol, &data).map(Reply::Text);
                }
                let call = native(choice, &mut ids)?;
                let prefix = choice["message"]["content"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                (call, prefix)
            };
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled");
            }
            let result = match host.invoke(&call.name, &call.arguments, cancel)? {
                Outcome::Display(text) => {
                    return display(&prefix, text).map(Reply::Display);
                }
                Outcome::Evidence(text) => text,
            };
            if round + 1 == ROUNDS {
                return Err(LIMIT);
            }
            append_evidence(
                &mut body,
                prompt.len(),
                ids.last().ok_or(BAD)?,
                &call,
                &result,
                super::context::input_budget(target).saturating_sub(system.len()),
            )?;
        }
        Err(LIMIT)
    })
}

const CONTEXT: &str = "Tool exchange exceeds the model context. Select a smaller range or increase the context window.";
// Keep the original question and drop oldest complete call/result pairs first.
// Never split a JSON object or strip the indication that evidence was shortened.
fn append_evidence(
    body: &mut Value,
    prompt_len: usize,
    id: &str,
    call: &Call,
    result: &str,
    budget: usize,
) -> Result<()> {
    let schema = body["tools"].to_string().len();
    let messages = body["messages"].as_array_mut().ok_or(INVALID)?;
    let request = json!({"role":"assistant","content":null,"tool_calls":[{
        "id":id, "type":"function","function":{"name":call.name,"arguments":call.arguments.to_string()}
    }]});
    let prefix = messages
        .iter()
        .take_while(|m| m["role"] == "system" || m["role"] == "user")
        .count();
    let used = schema + request.to_string().len() + id.len() + 64 + prompt_len;
    let mut history: usize = messages[prefix..].iter().map(|m| m.to_string().len()).sum();
    while messages.len() >= prefix + 2 && used + history + result.len() > budget {
        for old in messages.drain(prefix..prefix + 2) {
            history -= old.to_string().len();
        }
    }
    let evidence = bounded(result, budget.saturating_sub(used + history))?;
    messages.push(request);
    messages.push(json!({"role":"tool","tool_call_id":id,"content":evidence}));
    Ok(())
}

fn bounded(result: &str, room: usize) -> Result<String> {
    const MORE: &str = "\n[Result shortened]";
    if result.len() <= room {
        return Ok(result.to_owned());
    }
    if room < 64 {
        return Err(CONTEXT);
    }
    let end = result.floor_char_boundary(room - MORE.len());
    Ok(format!("{}{MORE}", &result[..end]))
}

struct Call {
    name: String,
    arguments: Value,
}

// Match the leading reasoning blocks that the conversation UI separates.
fn after_thinking(text: &str) -> Option<&str> {
    let mut body = text.trim_start();
    while let Some(reasoning) = body.strip_prefix("<think>") {
        body = reasoning.split_once("</think>")?.1.trim_start();
    }
    Some(body)
}

fn display(prefix: &str, text: String) -> Result<String> {
    // Never let a partial reasoning block consume a validated tool result.
    let Some(prose) = after_thinking(prefix) else {
        return Ok(text);
    };
    if prefix.is_empty() {
        return Ok(text);
    }
    let summary = if prose.is_empty() && text.starts_with("```reviewable") {
        "\n\nReview the proposed wording below."
    } else {
        ""
    };
    if prose.contains("```reviewable") || prefix.len() + summary.len() + text.len() + 2 > super::MAX
    {
        return Err(BAD);
    }
    Ok(format!("{prefix}{summary}\n\n{text}"))
}

fn native(choice: &Value, ids: &mut Vec<String>) -> Result<Call> {
    let msg = &choice["message"];
    if !msg["refusal"].is_null() {
        return Err(REFUSED);
    }
    if choice["finish_reason"] != "tool_calls" {
        finish(&choice["finish_reason"])?;
        return Err(BAD);
    }
    let [call] = msg["tool_calls"].as_array().ok_or(BAD)?.as_slice() else {
        return Err(BAD);
    };
    let id = call["id"].as_str().ok_or(BAD)?;
    if msg["role"] != "assistant"
        || call["type"] != "function"
        || id.is_empty()
        || id.len() > 256
        || id.chars().any(char::is_control)
        || ids.iter().any(|old| old == id)
    {
        return Err(BAD);
    }
    ids.push(id.into());
    let function = &call["function"];
    Ok(Call {
        name: function["name"].as_str().ok_or(BAD)?.into(),
        arguments: serde_json::from_str(function["arguments"].as_str().ok_or(BAD)?)
            .map_err(|_| BAD)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_review_repeated_reads_keep_latest() {
        let mut body = json!({"messages":[{"role":"user","content":"Q"}],"tools":[]});
        for n in 1..=2 {
            let call = Call {
                name: "read_source".into(),
                arguments: json!({"start":n,"end":n}),
            };
            append_evidence(
                &mut body,
                1,
                &n.to_string(),
                &call,
                &format!("{n}: {}", "界".repeat(4000)),
                1024,
            )
            .unwrap();
        }
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0]["content"], "Q");
        assert_eq!(messages[2]["tool_call_id"], "2");
        let data = messages[2]["content"].as_str().unwrap();
        assert!(
            data.starts_with("2: 界") && data.ends_with("[Result shortened]") && data.len() < 1024
        );
    }

    #[test]
    fn truncated_parallel_and_replayed_calls_never_reach_the_host() {
        let call =
            json!({"id":"id","type":"function","function":{"name":"read_source","arguments":"{}"}});
        let mut choice =
            json!({"message":{"role":"assistant","tool_calls":[call]},"finish_reason":"length"});
        let mut ids = Vec::new();
        assert!(matches!(
            native(&choice, &mut ids),
            Err(super::super::TRUNCATED)
        ));
        choice["finish_reason"] = json!("tool_calls");
        choice["message"]["tool_calls"] = json!([call, call]);
        assert!(native(&choice, &mut ids).is_err());
        choice["message"]["tool_calls"] = json!([call]);
        assert!(native(&choice, &mut ids).is_ok());
        assert!(native(&choice, &mut ids).is_err());
    }
}
