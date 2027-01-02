//! Bedrock Converse keeps the full assistant message (including signed reasoning)
//! paired with its result. Never replay reasoning in another question or log it.
use super::{
    ApiModelConfig, BAD, Call, Conversation, REJECTED, Result, Step, Value, bounded_evidence,
};
use crate::bedrock::{append, failure, finish, inference};
use aws_sdk_bedrockruntime::{
    Client,
    types::{
        ContentBlock, ConversationRole, Message, ReasoningContentBlock, SystemContentBlock, Tool,
        ToolConfiguration, ToolInputSchema, ToolResultBlock, ToolResultContentBlock,
        ToolSpecification,
    },
};
use aws_smithy_json::{
    deserialize::{json_token_iter, token::expect_document},
    serialize::JsonValueWriter,
};

fn configuration(config: &Value) -> Result<ToolConfiguration> {
    let mut builder = ToolConfiguration::builder();
    for entry in config["tools"].as_array().ok_or(BAD)? {
        let spec = &entry["toolSpec"];
        let schema = spec["inputSchema"]["json"].to_string();
        let document =
            expect_document(&mut json_token_iter(schema.as_bytes()).peekable()).map_err(|_| BAD)?;
        let tool = ToolSpecification::builder()
            .name(spec["name"].as_str().ok_or(BAD)?)
            .description(spec["description"].as_str().ok_or(BAD)?)
            .input_schema(ToolInputSchema::Json(document))
            .build()
            .map_err(|_| BAD)?;
        builder = builder.tools(Tool::ToolSpec(tool));
    }
    builder.build().map_err(|_| BAD)
}

fn user(block: ContentBlock) -> Result<Message> {
    Message::builder()
        .role(ConversationRole::User)
        .content(block)
        .build()
        .map_err(|_| BAD)
}

pub(super) struct Session<'a> {
    client: Client,
    target: &'a ApiModelConfig,
    system: &'a str,
    tools: ToolConfiguration,
    messages: Vec<Message>,
    ids: Vec<String>,
    remaining: usize,
}

impl<'a> Session<'a> {
    pub(super) fn new(
        client: Client,
        target: &'a ApiModelConfig,
        system: &'a str,
        prompt: crate::provider::Prompt<'_>,
        body: &Value,
        budget: usize,
    ) -> Result<Self> {
        let config = &body["toolConfig"];
        Ok(Self {
            client,
            target,
            system,
            tools: configuration(config)?,
            messages: crate::bedrock::messages(prompt)?,
            ids: Vec::new(),
            remaining: budget.saturating_sub(prompt.text.len() + config.to_string().len()),
        })
    }

    fn receive(&mut self, reason: &str, message: &Message) -> Result<Step> {
        if message.role() != &ConversationRole::Assistant {
            return Err(BAD);
        }
        let mut prefix = String::new();
        let mut request = None;
        let mut overhead = 192;
        for block in message.content() {
            match block {
                ContentBlock::Text(text) => append(&mut prefix, text)?,
                ContentBlock::ToolUse(tool) if request.is_none() && tool.r#type().is_none() => {
                    request = Some(tool);
                }
                ContentBlock::ReasoningContent(ReasoningContentBlock::ReasoningText(r)) => {
                    overhead += r.text().len() + r.signature().map_or(0, str::len);
                }
                ContentBlock::ReasoningContent(ReasoningContentBlock::RedactedContent(blob)) => {
                    overhead += blob.as_ref().len() * 2;
                }
                _ => return Err(BAD),
            }
        }
        if reason != "tool_use" {
            let answer = finish(reason, prefix)?;
            return if request.is_none() {
                Ok(Step::Answer(answer))
            } else {
                Err(BAD)
            };
        }
        let tool = request.ok_or(BAD)?;
        let id = tool.tool_use_id();
        if id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            || self.ids.iter().any(|old| old == id)
        {
            return Err(BAD);
        }
        let mut args = String::new();
        JsonValueWriter::new(&mut args).document(tool.input());
        if args.len() > 1024 * 1024 {
            return Err(BAD);
        }
        let arguments: Value = serde_json::from_str(&args).map_err(|_| BAD)?;
        if !arguments.is_object() {
            return Err(BAD);
        }
        self.remaining = self.remaining.saturating_sub(
            overhead + prefix.len() + args.len() + tool.name().len() + id.len() * 2,
        );
        self.messages.push(message.clone());
        self.ids.push(id.to_owned());
        Ok(Step::Invoke(
            Call {
                name: tool.name().to_owned(),
                arguments,
            },
            prefix.trim().to_owned(),
        ))
    }
}

impl Conversation for Session<'_> {
    async fn next(&mut self, usage: &crate::provider::UsageLog) -> Result<Step> {
        let request = self
            .client
            .converse()
            .model_id(&self.target.provider_model_id)
            .set_messages(Some(self.messages.clone()))
            .tool_config(self.tools.clone())
            .inference_config(inference(self.target));
        let request = if self.system.is_empty() {
            request
        } else {
            request.system(SystemContentBlock::Text(self.system.into()))
        };
        let response = Box::pin(request.send()).await.map_err(|e| {
            if e.as_service_error().is_some_and(
                aws_sdk_bedrockruntime::operation::converse::ConverseError::is_validation_exception,
            ) {
                REJECTED
            } else {
                failure(&e)
            }
        })?;
        usage.record(crate::provider::InputUsage::bedrock(response.usage()));
        let message = response
            .output()
            .ok_or(BAD)?
            .as_message()
            .map_err(|_| BAD)?;
        self.receive(response.stop_reason().as_str(), message)
    }

    fn evidence(&mut self, call: &Call, result: &str) -> Result<()> {
        let text = bounded_evidence(&call.name, &call.arguments, result, self.remaining)?;
        self.remaining -= text.len();
        let block = ToolResultBlock::builder()
            .tool_use_id(self.ids.last().ok_or(BAD)?)
            .content(ToolResultContentBlock::Text(text))
            .build()
            .map_err(|_| BAD)?;
        self.messages.push(user(ContentBlock::ToolResult(block))?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{
        Protocol,
        tools::{Host, Outcome, Reply, drive, initial},
    };
    use serde_json::json;
    use std::sync::atomic::AtomicBool;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct Fixture(Vec<String>);
    impl Host for Fixture {
        fn definitions(&self) -> Vec<Value> {
            ["read_source","annotate"].map(|name|
                json!({"type":"function","function":{"name":name,"description":"Fixture tool",
                "parameters":{"type":"object","properties":{"line":{"type":"integer","minimum":1}},"required":["line"],"additionalProperties":false}}})
            ).into()
        }
        fn invoke(&mut self, name: &str, args: &Value, _: &AtomicBool) -> Result<Outcome> {
            if args != &json!({"line":4}) {
                return Err("Unexpected arguments");
            }
            self.0.push(name.into());
            match name {
                "read_source" => Ok(Outcome::Evidence("4: take()".into())),
                "annotate" => Ok(Outcome::Proposal),
                _ => Err("Unexpected tool"),
            }
        }
    }
    fn session<'a>(target: &'a ApiModelConfig, body: &Value) -> Session<'a> {
        let creds = aws_sdk_bedrockruntime::config::Credentials::new(
            "fixture",
            "test-secret",
            None,
            None,
            "test",
        );
        Session::new(
            crate::bedrock::configured(target, creds),
            target,
            "Guide",
            "Question".into(),
            body,
            8192,
        )
        .unwrap()
    }
    #[tokio::test]
    async fn signed_converse_round_trip_matches_preview_and_preserves_tool_ids() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = ApiModelConfig {
            protocol: Protocol::BedrockConverse,
            api_root: format!("http://{}", listener.local_addr().unwrap()),
            region: "us-west-2".into(),
            provider_model_id: "fixture".into(),
            limit: Some(2048),
            ..ApiModelConfig::default()
        };
        let mut host = Fixture(Vec::new());
        let body = initial(&target, "Guide", "Question".into(), &host);
        assert_eq!(
            body["toolConfig"]["tools"][0]["toolSpec"]["inputSchema"]["json"]["required"],
            json!(["line"])
        );
        let server = async {
            let mut expected = body.clone();
            for (id, name) in [("first", "read_source"), ("second", "annotate")] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                let mut part = [0; 4096];
                loop {
                    let len = socket.read(&mut part).await.unwrap();
                    assert_ne!(len, 0);
                    bytes.extend_from_slice(&part[..len]);
                    if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n")
                        && let Ok(actual) = serde_json::from_slice::<Value>(&bytes[pos + 4..])
                    {
                        assert_eq!(actual, expected);
                        assert!(
                            String::from_utf8_lossy(&bytes[..pos]).contains("AWS4-HMAC-SHA256")
                        );
                        break;
                    }
                }
                let message = json!({"role":"assistant","content":[
                    {"reasoningContent":{"reasoningText":{"text":"private","signature":"signed"}}},
                    {"text":"Explanation."},
                    {"toolUse":{"name":name,"toolUseId":id,"input":{"line":4}}}
                ]});
                let messages = expected["messages"].as_array_mut().unwrap();
                messages.push(message.clone());
                messages.push(json!({"role":"user","content":[{"toolResult":{"toolUseId":id,"content":[{"text":"4: take()"}]}}]}));
                let data=json!({"output":{"message":message},"stopReason":"tool_use","usage":{"inputTokens":10,"outputTokens":8,"totalTokens":18},"metrics":{"latencyMs":1}}).to_string();
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",
                    data.len()
                );
                socket.write_all(reply.as_bytes()).await.unwrap();
            }
        };
        let cancel = AtomicBool::new(false);
        let request = Box::pin(drive(session(&target, &body), &mut host, &cancel));
        let ((), reply) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            tokio::join!(server, request)
        })
        .await
        .unwrap();
        assert_eq!(host.0, ["read_source", "annotate"]);
        assert!(
            matches!(reply,Ok(Reply::Proposal(text,args)) if text=="Explanation." && args==json!({"line":4}))
        );
    }

    #[test]
    fn invalid_tool_turns_never_become_actions() {
        let target = ApiModelConfig {
            protocol: Protocol::BedrockConverse,
            api_root: "http://127.0.0.1:1".into(),
            region: "us-west-2".into(),
            ..ApiModelConfig::default()
        };
        let body = initial(&target, "Guide", "Question".into(), &Fixture(vec![]));
        let mut session = session(&target, &body);
        let tool = ContentBlock::ToolUse(
            aws_sdk_bedrockruntime::types::ToolUseBlock::builder()
                .name("read_source")
                .tool_use_id("one")
                .input(expect_document(&mut json_token_iter(br#"{"line":4}"#).peekable()).unwrap())
                .build()
                .unwrap(),
        );
        let assistant = |content| {
            Message::builder()
                .role(ConversationRole::Assistant)
                .set_content(Some(content))
                .build()
                .unwrap()
        };
        let single = assistant(vec![tool.clone()]);
        let parallel = assistant(vec![tool.clone(), tool]);
        let text = assistant(vec![ContentBlock::Text("Answer".into())]);
        assert!(matches!(session.receive("end_turn",&text),Ok(Step::Answer(s)) if s=="Answer"));
        assert!(session.receive("tool_use", &text).is_err());
        assert!(session.receive("tool_use", &parallel).is_err());
        for reason in [
            "max_tokens",
            "content_filtered",
            "guardrail_intervened",
            "end_turn",
        ] {
            assert!(session.receive(reason, &single).is_err());
        }
        assert!(matches!(
            session.receive("tool_use", &single),
            Ok(Step::Invoke(..))
        ));
        assert!(session.receive("tool_use", &single).is_err());
    }
}
