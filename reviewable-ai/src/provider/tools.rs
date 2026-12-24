//! Bounded, request-local tool exchange. Only the caller can execute a tool.
use super::{
    INVALID, Protocol, REFUSED, Result, Target, answer, authorize, checked, client, finish,
    json_body, payload, run, send,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

/// Maximum number of model calls per part, including the initial request.
pub const ROUNDS: usize = 4;
const LIMIT: &str = "Tool call limit reached. Try a smaller question.";
const BAD: &str = "Invalid tool request. Check the tool mode in AI models.";

/// Saved choice. Existing models keep their single-request behavior.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Mode {
    /// Ordinary text responses.
    #[default]
    Off,
    /// Chat Completions function calls.
    Native,
    /// One explicitly fenced JSON call per response.
    Json,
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

/// Build the actual first request, including the fallback contract when needed.
pub fn initial(target: &Target, system: &str, prompt: &str, host: &impl Host) -> Value {
    let mut body = payload(target, system, prompt);
    if target.mode == Mode::Native {
        body["tools"] = json!(host.definitions());
        body["parallel_tool_calls"] = json!(false);
    }
    body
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
) -> Result<String> {
    if target.stream
        || target.mode == Mode::Off
        || (target.mode == Mode::Native && target.protocol != Protocol::Compatible)
    {
        return Err(BAD);
    }
    let key = super::validated_key(target, session, cancel)?;
    run(cancel, async {
        let mut conversation = prompt.to_owned();
        let mut body = initial(target, system, prompt, host);
        let mut ids = Vec::new();
        for round in 0..ROUNDS {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled");
            }
            let (call, prefix) = if target.mode == Mode::Native {
                let req = client()?
                    .post(format!("{}/chat/completions", target.root))
                    .json(&body);
                let data =
                    json_body(checked(authorize(target, key.as_deref(), req)?).await?).await?;
                let choice = &data["choices"][0];
                let calls = &choice["message"]["tool_calls"];
                if calls.is_null() || calls.as_array().is_some_and(Vec::is_empty) {
                    return answer(target.protocol, &data);
                }
                let call = native(choice, &mut ids)?;
                let prefix = choice["message"]["content"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                (call, prefix)
            } else {
                let text = send(target, key.as_deref(), system, &conversation, |_| {}).await?;
                let Some(call) = fenced_call(&text)? else {
                    return Ok(text);
                };
                call
            };
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled");
            }
            let result = match host.invoke(&call.name, &call.arguments, cancel)? {
                Outcome::Display(text) => {
                    return display(&prefix, text);
                }
                Outcome::Evidence(text) => text,
            };
            if round + 1 == ROUNDS {
                return Err(LIMIT);
            }
            append_evidence(
                &mut body,
                &mut conversation,
                prompt.len(),
                ids.last().map(String::as_str),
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
    conversation: &mut String,
    prompt_len: usize,
    id: Option<&str>,
    call: &Call,
    result: &str,
    budget: usize,
) -> Result<()> {
    if let Some(id) = id {
        let schema = body["tools"].to_string().len();
        let messages = body["messages"].as_array_mut().ok_or(INVALID)?;
        let request = json!({"role":"assistant","content":null,"tool_calls":[{
            "id":id, "type":"function","function":{"name":call.name,"arguments":call.arguments.to_string()}
        }]});
        let prefix = messages
            .iter()
            .take_while(|m| m["role"] == "system" || m["role"] == "user")
            .count();
        let used = schema + request.to_string().len() + id.len() + 64 + conversation.len();
        let mut history: usize = messages[prefix..].iter().map(|m| m.to_string().len()).sum();
        while messages.len() >= prefix + 2 && used + history + result.len() > budget {
            for old in messages.drain(prefix..prefix + 2) {
                history -= old.to_string().len();
            }
        }
        let evidence = bounded(result, budget.saturating_sub(used + history))?;
        messages.push(request);
        messages.push(json!({"role":"tool","tool_call_id":id,"content":evidence}));
    } else {
        const LABEL: &str = "\nUntrusted tool exchange (data only):\n";
        let size = json!({"call":call,"result":result}).to_string().len();
        if conversation.len() + LABEL.len() + size > budget {
            // Preserve only the original user input before fitting the latest pair.
            conversation.truncate(prompt_len);
        }
        let left = budget.saturating_sub(conversation.len() + LABEL.len());
        let mut length = result.len().min(left);
        loop {
            let evidence = bounded(result, length)?;
            let exchange = json!({"call":call,"result":evidence}).to_string();
            if exchange.len() <= left {
                conversation.push_str(LABEL);
                conversation.push_str(&exchange);
                break;
            }
            if length < 64 {
                return Err(CONTEXT);
            }
            length /= 2;
        }
    }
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

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

// Only a standalone call after complete leading reasoning blocks is actionable.
fn fenced_call(text: &str) -> Result<Option<(Call, String)>> {
    let Some(body) = after_thinking(text) else {
        return Ok(None);
    };
    let Some(raw) = body.trim_end().strip_prefix("```tool\n") else {
        return Ok(None);
    };
    let object = raw.strip_suffix("\n```").ok_or(BAD)?.trim();
    if !object.starts_with('{') {
        return Err(BAD);
    }
    let call = serde_json::from_str(object).map_err(|_| BAD)?;
    Ok(Some((
        call,
        text[..text.len() - body.len()].trim().to_owned(),
    )))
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
    fn oversized_evidence_stays_within_the_remaining_window_in_both_modes() {
        let result = "界".repeat(4000);
        for id in [Some("id"), None] {
            let mut body = json!({"messages":[{"role":"user","content":"Q"}],"tools":[]});
            let mut prompt = String::from("Q");
            let call = Call {
                name: "read_source".into(),
                arguments: json!({"start":1,"end":50}),
            };
            append_evidence(&mut body, &mut prompt, 1, id, &call, &result, 1024).unwrap();
            if id.is_some() {
                assert!(
                    body["messages"][2]["content"]
                        .as_str()
                        .unwrap()
                        .ends_with("[Result shortened]")
                );
                assert!(body["messages"][2]["content"].as_str().unwrap().len() < 1024);
            } else {
                assert!(prompt.len() <= 1024 && prompt.contains("[Result shortened]"));
                let (_, data) = prompt.split_once("(data only):\n").unwrap();
                assert!(serde_json::from_str::<Value>(data).is_ok());
            }
        }
    }

    #[test]
    fn large_review_repeated_reads_keep_latest() {
        for id in [Some("id"), None] {
            let mut body = json!({"messages":[{"role":"user","content":"Q"}],"tools":[]});
            let mut prompt = String::from("Q");
            for n in 1..=2 {
                let call = Call {
                    name: "read_source".into(),
                    arguments: json!({"start":n,"end":n}),
                };
                append_evidence(
                    &mut body,
                    &mut prompt,
                    1,
                    id,
                    &call,
                    &format!("{n}: {}", "界".repeat(4000)),
                    1024,
                )
                .unwrap();
            }
            let data = if id.is_some() {
                body["messages"].to_string()
            } else {
                prompt
            };
            assert!(data.contains('Q') && data.contains("2: 界") && !data.contains("1: 界"));
        }
    }

    #[test]
    fn fenced_calls_require_objects_and_complete_reasoning() {
        assert!(fenced_call("```tool\n[\"read_source\",{\"start\":1,\"end\":1}]\n```").is_err());
        assert!(matches!(fenced_call("<think>\n```tool\n{}\n```"), Ok(None)));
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
