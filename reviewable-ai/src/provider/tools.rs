//! Bounded, request-local tool exchange. Only the caller can execute a tool.
#[cfg(feature = "bedrock")]
mod bedrock;
use super::{
    ApiModelConfig, INVALID, REFUSED, Result, answer, authorize, checked_with_hint, client, finish,
    json_body, payload, run,
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

/// Maximum number of model calls per part, including the initial request.
pub const ROUNDS: usize = 4;
const LIMIT: &str = "Tool call limit reached. Try a smaller question.";
const REJECTED: &str = "Request rejected. Check the context size and choose a model that supports native function calling.";
const BAD: &str = "Invalid function call. Choose a model that supports native review tools.";

/// Host decision after validating a call.
#[derive(Debug)]
#[non_exhaustive]
pub enum Outcome {
    /// Return limited evidence to the same model.
    Evidence(String),
    /// The host validated the call arguments as a local note proposal.
    Proposal,
    /// Present a diagram without another inference.
    Display(String),
}

/// A request's explicitly authorized capabilities.
pub trait Host {
    /// Usage for the current request, including every lookup round.
    fn usage(&self) -> super::UsageLog {
        super::UsageLog::default()
    }

    /// Chat Completions function definitions.
    fn definitions(&self) -> Vec<Value>;
    /// Validate the entire argument object before taking action.
    ///
    /// # Errors
    /// Reject unsupported calls and invalid arguments with a display-safe message.
    fn invoke(&mut self, name: &str, args: &Value, cancel: &AtomicBool) -> Result<Outcome>;
}

/// Native tool configuration used for both context budgeting and request previews.
/// A CLI provider reserves the same schema allowance as Chat Completions.
pub fn configuration(protocol: Option<super::Protocol>, host: &impl Host) -> Value {
    let tools = host.definitions();
    if protocol == Some(super::Protocol::BedrockConverse) {
        let specs: Vec<_> = tools.iter().map(|tool| {
            let f = &tool["function"];
            json!({"toolSpec":{"name":f["name"],"description":f["description"],"inputSchema":{"json":f["parameters"]}}})
        }).collect();
        json!({"toolConfig":{"tools":specs}})
    } else {
        json!({"tools":tools,"parallel_tool_calls":false})
    }
}

/// Build the actual first request, including the available functions.
pub fn initial(
    target: &ApiModelConfig,
    system: &str,
    prompt: super::Prompt<'_>,
    host: &impl Host,
) -> Value {
    let mut body = payload(target, system, prompt);
    if let (Some(body), Value::Object(fields)) = (
        body.as_object_mut(),
        configuration(Some(target.protocol), host),
    ) {
        body.extend(fields);
    }
    body
}

/// The origin of a reply determines whether its structured content is actionable.
#[derive(Debug)]
#[non_exhaustive]
pub enum Reply {
    /// Plain assistant content.
    Text(String),
    /// Assistant explanation and validated native arguments.
    Proposal(String, Value),
    /// Validated result produced by the local tool host.
    Display(String),
}

impl Reply {
    /// Text for rendering or console output.
    pub fn text(&self) -> &str {
        match self {
            Self::Text(s) | Self::Display(s) | Self::Proposal(s, _) => s,
        }
    }
}

/// Run a bounded exchange. Call only on a background worker.
///
/// # Errors
/// Returns a static error on cancellation, transport or protocol failure.
pub fn exchange(
    target: &ApiModelConfig,
    session: Option<String>,
    system: &str,
    prompt: super::Prompt<'_>,
    host: &mut impl Host,
    cancel: &AtomicBool,
) -> Result<Reply> {
    if target.stream {
        return Err(BAD);
    }
    let key = super::validated_key(target, session, cancel)?;
    run(cancel, async {
        let body = initial(target, system, prompt, host);
        let budget = super::context::input_budget(target).saturating_sub(
            system.len() + prompt.history.iter().map(super::Turn::cost).sum::<usize>(),
        );
        #[cfg(feature = "bedrock")]
        if target.protocol == super::Protocol::BedrockConverse {
            let session = bedrock::Session::new(
                crate::bedrock::client(target).await?,
                target,
                system,
                prompt,
                &body,
                budget,
            )?;
            return drive(session, host, cancel).await;
        }
        let session = Chat {
            target,
            key: key.as_deref(),
            body,
            ids: Vec::new(),
            budget,
            prompt_len: prompt.text.len(),
        };
        drive(session, host, cancel).await
    })
}

enum Step {
    Answer(String),
    Invoke(Call, String),
}

trait Conversation {
    async fn next(&mut self, usage: &super::UsageLog) -> Result<Step>;
    fn evidence(&mut self, call: &Call, result: &str) -> Result<()>;
}

async fn drive(
    mut session: impl Conversation,
    host: &mut impl Host,
    cancel: &AtomicBool,
) -> Result<Reply> {
    for round in 0..ROUNDS {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        let (call, prefix) = match session.next(&host.usage()).await? {
            Step::Answer(text) => return Ok(Reply::Text(text)),
            Step::Invoke(call, prefix) => (call, prefix),
        };
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        if round + 1 == ROUNDS
            && !matches!(
                call.name.as_str(),
                "annotate" | "revise_annotation" | "render_diagram"
            )
        {
            return Err(LIMIT);
        }
        match host.invoke(&call.name, &call.arguments, cancel)? {
            Outcome::Proposal => return Ok(proposal(prefix, call.arguments)),
            Outcome::Display(text) => return display(&prefix, text).map(Reply::Display),
            Outcome::Evidence(_) if round + 1 == ROUNDS => return Err(LIMIT),
            Outcome::Evidence(text) => session.evidence(&call, &text)?,
        }
    }
    Err(LIMIT)
}

struct Chat<'a> {
    target: &'a ApiModelConfig,
    key: Option<&'a str>,
    body: Value,
    ids: Vec<String>,
    budget: usize,
    prompt_len: usize,
}
impl Conversation for Chat<'_> {
    async fn next(&mut self, usage: &super::UsageLog) -> Result<Step> {
        let req = client()?
            .post(format!("{}/chat/completions", self.target.api_root))
            .json(&self.body);
        let data = json_body(checked_with_hint(authorize(self.key, req), REJECTED).await?).await?;
        usage.record(super::InputUsage::chat(&data["usage"]));
        let choice = &data["choices"][0];
        let calls = &choice["message"]["tool_calls"];
        if calls.is_null() || calls.as_array().is_some_and(Vec::is_empty) {
            return answer(&data).map(Step::Answer);
        }
        let call = native(choice, &mut self.ids)?;
        let prefix = choice["message"]["content"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        Ok(Step::Invoke(call, prefix))
    }
    fn evidence(&mut self, call: &Call, result: &str) -> Result<()> {
        append_evidence(
            &mut self.body,
            self.prompt_len,
            self.ids.last().ok_or(BAD)?,
            call,
            result,
            self.budget,
        )
    }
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
    // Only evict tool-call/result pairs from this exchange.
    let prefix = messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .ok_or(INVALID)?
        + 1;
    let used = schema + request.to_string().len() + id.len() + 64 + prompt_len;
    let mut history: usize = messages[prefix..].iter().map(|m| m.to_string().len()).sum();
    while messages.len() >= prefix + 2 && used + history + result.len() > budget {
        for old in messages.drain(prefix..prefix + 2) {
            history -= old.to_string().len();
        }
    }
    let evidence = bounded_evidence(
        &call.name,
        &call.arguments,
        result,
        budget.saturating_sub(used + history),
    )?;
    messages.push(request);
    messages.push(json!({"role":"tool","tool_call_id":id,"content":evidence}));
    Ok(())
}

/// Shorten evidence without dropping a message page's continuation.
/// The offset counts bytes of the unescaped message, excluding the footer.
///
/// # Errors
/// Returns an error if the context cannot fit a useful result.
pub fn bounded_evidence(name: &str, args: &Value, result: &str, room: usize) -> Result<String> {
    const MORE: &str = "\n[Result shortened]";
    if result.len() <= room {
        return Ok(result.to_owned());
    }
    if room < 64 {
        return Err(CONTEXT);
    }
    if name == "read_message" {
        // Reserve enough for a full u64 and the footer, including any
        // shorter footer already present at the end of a partial page.
        let end = result.floor_char_boundary(room - 36);
        let next = args["offset"]
            .as_u64()
            .and_then(|n| n.checked_add(u64::try_from(end).ok()?))
            .ok_or(BAD)?;
        return Ok(format!("{}\n[Next offset {next}]", &result[..end]));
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

fn proposal(prefix: String, arguments: Value) -> Reply {
    let summary = match after_thinking(&prefix) {
        None => "Review the proposed wording below.".to_owned(),
        Some("") => format!("{prefix}\n\nReview the proposed wording below."),
        Some(_) => prefix,
    };
    Reply::Proposal(summary, arguments)
}

fn display(prefix: &str, text: String) -> Result<String> {
    if prefix.is_empty() || after_thinking(prefix).is_none() {
        return Ok(text);
    }
    if prefix.len() + text.len() + 2 > super::MAX {
        return Err(BAD);
    }
    Ok(format!("{prefix}\n\n{text}"))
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

    #[tokio::test]
    async fn last_round_cannot_send_an_unused_web_request() {
        struct Repeat;
        impl Conversation for Repeat {
            fn next(
                &mut self,
                _: &crate::provider::UsageLog,
            ) -> impl Future<Output = Result<Step>> {
                std::future::ready(Ok(Step::Invoke(
                    Call {
                        name: "fetch_url".into(),
                        arguments: json!({}),
                    },
                    String::new(),
                )))
            }
            fn evidence(&mut self, _: &Call, _: &str) -> Result<()> {
                Ok(())
            }
        }
        #[derive(Default)]
        struct Counter(usize);
        impl Host for Counter {
            fn definitions(&self) -> Vec<Value> {
                vec![]
            }
            fn invoke(&mut self, _: &str, _: &Value, _: &AtomicBool) -> Result<Outcome> {
                self.0 += 1;
                Ok(Outcome::Evidence("page".into()))
            }
        }
        let mut host = Counter::default();
        assert!(matches!(
            drive(Repeat, &mut host, &AtomicBool::new(false)).await,
            Err(LIMIT)
        ));
        assert_eq!(host.0, ROUNDS - 1);
    }

    #[test]
    fn shortened_message_preserves_utf8_page_offset() {
        let mut body = json!({"messages":[{"role":"user","content":"Q"}],"tools":[]});
        let call = Call {
            name: "read_message".into(),
            arguments: json!({"turn":"t4","offset":93}),
        };
        append_evidence(
            &mut body,
            1,
            "a",
            &call,
            &format!("{}\n[Next offset 2139]", "界".repeat(682)),
            512,
        )
        .unwrap();
        let text = body["messages"][2]["content"].as_str().unwrap();
        let (page, next) = text.rsplit_once("\n[Next offset ").unwrap();
        assert!(page.starts_with('界') && text.len() < 512);
        assert_eq!(next, format!("{}]", 93 + page.len()));
    }

    #[test]
    fn large_review_repeated_reads_keep_latest() {
        let mut body = json!({"messages":[{"role":"user","content":"first"},{"role":"assistant","content":"answer"},{"role":"user","content":"Q"}],"tools":[]});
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
        assert_eq!(messages.len(), 5);
        assert_eq!(messages[1]["content"], "answer");
        assert_eq!(messages[2]["content"], "Q");
        assert_eq!(messages[4]["tool_call_id"], "2");
        let data = messages[4]["content"].as_str().unwrap();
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
