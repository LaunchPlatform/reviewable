//! Synthetic ACP v1 frames. Fake proof is independent of all provider messages.
use super::{Grok, Proof, Result, Transport};
use crate::{Backend, Billing, CliModelChoice, CliProvider, cli_backend};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

struct Fake<'a> {
    frames: VecDeque<Value>,
    proofs: VecDeque<Proof>,
    sent: &'a mut Vec<Value>,
}

impl Transport for Fake<'_> {
    fn directory(&self) -> &Path {
        Path::new("/isolated")
    }
    fn send(&mut self, message: &Value, _: &AtomicBool) -> Result<()> {
        self.sent.push(message.clone());
        Ok(())
    }
    fn receive(&mut self, _: &AtomicBool) -> Result<Value> {
        self.frames
            .pop_front()
            .ok_or("Unexpected end of test stream.")
    }
    fn interrupt(&mut self, message: &Value) {
        self.sent.push(message.clone());
    }
    fn verify(&mut self, _: &AtomicBool) -> Result<Proof> {
        self.proofs.pop_front().ok_or("Sign-in expired.")
    }
}

fn choice() -> CliModelChoice {
    CliModelChoice {
        provider: CliProvider::GrokBuild,
        account: "test".into(),
        model: "requested".into(),
    }
}

fn eligible() -> Proof {
    Proof {
        account: "test".into(),
        billing: Billing::Subscription,
        eligible_models: Some(vec!["requested".into()]),
    }
}

fn chunk(text: &str) -> Value {
    json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{
        "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}
    }}})
}

fn fixture(sent: &mut Vec<Value>) -> Grok<Fake<'_>> {
    let config = |current: &str| json!([{"type":"select","id":"model","category":"model","currentValue":current,"options":[{"value":"default"},{"value":"requested"}]}]);
    let mut private = chunk("private");
    private["params"]["update"]["sessionUpdate"] = json!("agent_thought_chunk");
    let frames = VecDeque::from([
        json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{},"_meta":{"billing":"subscription"}}}),
        json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"s","configOptions":config("default")}}),
        json!({"jsonrpc":"2.0","id":3,"result":{"configOptions":config("requested")}}),
        private,
        chunk("answer "),
        chunk("λ"),
        json!({"jsonrpc":"2.0","id":4,"result":{"stopReason":"end_turn"}}),
    ]);
    Grok {
        io: Fake {
            frames,
            proofs: VecDeque::from([eligible(), eligible()]),
            sent,
        },
        ready: None,
        usage: crate::provider::InputUsage::default(),
    }
}

#[test]
fn selects_verified_model_and_forwards_only_answer_text() {
    let mut sent = Vec::new();
    let mut chunks = Vec::new();
    let answer = cli_backend(&choice(), fixture(&mut sent))
        .answer("approved excerpt", &AtomicBool::new(false), |s| {
            chunks.push(s.to_owned());
        })
        .unwrap();
    assert_eq!(answer, "answer λ");
    assert_eq!(chunks, ["answer ", "λ"]);
    assert_eq!(sent.len(), 4);
    assert_eq!(
        sent[1]["params"],
        json!({"cwd":"/isolated","mcpServers":[]})
    );
    assert_eq!(
        sent[2]["params"],
        json!({"sessionId":"s","configId":"model","value":"requested"})
    );
    assert_eq!(
        sent[3]["params"],
        json!({"sessionId":"s","prompt":[{"type":"text","text":"approved excerpt"}]})
    );
    assert!(
        sent[..3]
            .iter()
            .all(|v| !v.to_string().contains("approved excerpt"))
    );
}

#[test]
fn refuses_unverified_billing_and_changed_account_before_prompt() {
    for proof in [
        None,
        Some(Proof {
            billing: Billing::ApiKey,
            ..eligible()
        }),
        Some(Proof {
            billing: Billing::Unknown,
            ..eligible()
        }),
        Some(Proof {
            account: "changed".into(),
            ..eligible()
        }),
        Some(Proof {
            eligible_models: Some(vec!["default".into()]),
            ..eligible()
        }),
    ] {
        let mut sent = Vec::new();
        let mut grok = fixture(&mut sent);
        grok.io.proofs.truncate(1);
        grok.io.proofs.extend(proof);
        assert!(
            cli_backend(&choice(), grok)
                .answer("sensitive", &AtomicBool::new(false), |_| panic!(
                    "unexpected output"
                ))
                .is_err()
        );
        assert!(!sent.iter().any(|v| v["method"] == "session/prompt"));
    }
}

#[test]
fn missing_capabilities_or_model_fallback_block_disclosure() {
    for (i, key, replacement) in [
        (0, "protocolVersion", json!(2)),
        (0, "agentCapabilities", Value::Null),
        (1, "configOptions", json!([])),
        (
            2,
            "configOptions",
            json!([{"id":"model","category":"model","type":"select","currentValue":"default","options":[{"value":"default"},{"value":"requested"}]}]),
        ),
    ] {
        let mut sent = Vec::new();
        let mut grok = fixture(&mut sent);
        grok.io.frames[i]["result"][key] = replacement;
        assert!(
            cli_backend(&choice(), grok)
                .answer("sensitive", &AtomicBool::new(false), |_| panic!(
                    "unexpected output"
                ))
                .is_err()
        );
        assert!(!sent.iter().any(|v| v["method"] == "session/prompt"));
    }
}

#[test]
fn stops_on_tools_and_wrong_session() {
    for (pointer, replacement) in [
        ("/params/sessionId", "old"),
        ("/params/update/sessionUpdate", "tool_call"),
    ] {
        let mut sent = Vec::new();
        let mut grok = fixture(&mut sent);
        *grok.io.frames[4].pointer_mut(pointer).unwrap() = json!(replacement);
        assert!(
            cli_backend(&choice(), grok)
                .answer("approved", &AtomicBool::new(false), |_| panic!(
                    "untrusted event"
                ))
                .is_err()
        );
        assert_eq!(sent.last().unwrap()["method"], "session/cancel");
    }
}

#[test]
fn interrupt_has_no_request_id_or_prompt() {
    let mut sent = Vec::new();
    let cancel = AtomicBool::new(false);
    let mut chunks = Vec::new();
    let answer = cli_backend(&choice(), fixture(&mut sent)).answer("approved", &cancel, |s| {
        chunks.push(s.to_owned());
        cancel.store(true, Ordering::Relaxed);
    });
    assert_eq!(answer, Err("Cancelled"));
    assert_eq!(chunks, ["answer "]);
    assert_eq!(
        sent.last().unwrap(),
        &json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"s"}})
    );
}

#[test]
fn acp_metadata_cannot_establish_subscription() {
    let mut sent = Vec::new();
    let mut grok = fixture(&mut sent);
    grok.io.proofs.clear();
    let answer = cli_backend(&choice(), grok).answer("sensitive", &AtomicBool::new(false), |_| {
        panic!("unexpected answer")
    });
    assert_eq!(answer, Err("Sign-in expired."));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["method"], "initialize");
}

#[test]
fn partial_output_requires_a_matching_successful_terminal_event() {
    for terminal in [
        json!({"jsonrpc":"2.0","id":4,"result":{"stopReason":"max_tokens"}}),
        json!({"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}),
        json!({"jsonrpc":"2.0","id":4,"error":{"code":-1,"message":"private lower-level error"}}),
    ] {
        let mut sent = Vec::new();
        let mut grok = fixture(&mut sent);
        *grok.io.frames.back_mut().unwrap() = terminal;
        let result =
            cli_backend(&choice(), grok).answer("approved", &AtomicBool::new(false), |_| {});
        assert!(!result.unwrap_err().contains("private"));
    }
}

fn progress(session: Option<&str>) -> Value {
    json!({"jsonrpc":"2.0","method":"_x.ai/session/setup",
        "params":{"method":"session/new","phase":"auth","sessionId":session}})
}

fn switched(session: &str, model: &str) -> Value {
    json!({"jsonrpc":"2.0","method":"_x.ai/session_notification",
        "params":{"sessionId":session,"update":{"sessionUpdate":"model_changed","model_id":model}}})
}

#[test]
fn setup_notices_can_interleave_without_becoming_answers() {
    let mut sent = Vec::new();
    let mut grok = fixture(&mut sent);
    grok.io.frames.insert(1, progress(None));
    grok.io.frames.insert(2, progress(Some("s")));
    grok.io.frames.insert(4, switched("s", "requested"));
    grok.io.frames.insert(5, json!({"jsonrpc":"2.0","method":"session/update",
        "params":{"sessionId":"s","update":{"sessionUpdate":"available_commands_update","availableCommands":[]}}}));
    let mut text = String::new();
    let answer = cli_backend(&choice(), grok)
        .answer("approved", &AtomicBool::new(false), |s| text.push_str(s))
        .unwrap();
    assert_eq!(answer, "answer λ");
    assert_eq!(text, "answer λ");
    assert_eq!(sent.len(), 4);
}

#[test]
fn mismatched_or_excessive_setup_notices_block_prompts() {
    for (index, event, count) in [
        (1, progress(Some("other")), 1),
        (1, progress(None), 65),
        (2, switched("other", "requested"), 1),
        (2, switched("s", "default"), 1),
        (2, chunk("unconfirmed"), 1),
    ] {
        let mut sent = Vec::new();
        let mut grok = fixture(&mut sent);
        for _ in 0..count {
            grok.io.frames.insert(index, event.clone());
        }
        let result =
            cli_backend(&choice(), grok).answer("sensitive", &AtomicBool::new(false), |_| {
                panic!("unexpected answer")
            });
        assert!(result.is_err());
        assert!(!sent.iter().any(|v| v["method"] == "session/prompt"));
    }
}

#[test]
fn probe_stops_before_session_creation() {
    for version in [1, 2] {
        let mut sent = Vec::new();
        let io = Fake {
            sent: &mut sent,
            proofs: VecDeque::new(),
            frames: VecDeque::from([json!({"jsonrpc":"2.0","id":1,"result":{
                "protocolVersion":version,"agentCapabilities":{}
            }})]),
        };
        let mut grok = Grok {
            io,
            ready: None,
            usage: crate::provider::InputUsage::default(),
        };
        assert_eq!(
            grok.initialize(&AtomicBool::new(false)).is_ok(),
            version == 1
        );
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["method"], "initialize");
        assert_eq!(sent[0]["params"]["clientCapabilities"]["terminal"], false);
    }
}

#[test]
fn browser_check_never_starts_a_session_even_with_available_credit() {
    let safe = "https://auth.x.ai/authorize?state=example";
    let available = json!({"creditUsagePercent":12.5});
    for (url, method, metered, config, expected) in [
        (
            safe,
            "grok.com",
            json!(false),
            available.clone(),
            Some(12.5),
        ),
        (
            "https://auth.x.ai.invalid/authorize",
            "grok.com",
            json!(false),
            available.clone(),
            None,
        ),
        (safe, "xai.api_key", json!(false), available.clone(), None),
        (safe, "grok.com", json!(true), available.clone(), None),
        (safe, "grok.com", Value::Null, available, None),
        (safe, "grok.com", json!(false), Value::Null, None),
        (safe, "grok.com", json!(false), json!({}), None),
        (
            safe,
            "grok.com",
            json!(false),
            json!({"creditUsagePercent":-1}),
            None,
        ),
        (
            safe,
            "grok.com",
            json!(false),
            json!({"creditUsagePercent":101}),
            None,
        ),
    ] {
        let reply = |id: u64, result: Value| json!({"jsonrpc":"2.0","id":id,"result":result});
        let mut sent = Vec::new();
        let io = Fake {
            sent: &mut sent,
            proofs: VecDeque::new(),
            frames: VecDeque::from([
                reply(
                    1,
                    json!({"protocolVersion":1,"agentCapabilities":{},"authMethods":[{"id":"grok.com"}]}),
                ),
                reply(3, json!({"auth_url":url,"mode":"loopback"})),
                reply(2, json!({})),
                reply(100, json!({"methodId":method})),
                reply(101, json!({"on_demand_enabled":metered,"config":config})),
            ]),
        };
        let mut grok = Grok {
            io,
            ready: None,
            usage: crate::provider::InputUsage::default(),
        };
        let result = grok.login(&AtomicBool::new(false), |opened| {
            assert_eq!(opened, safe);
            Ok(())
        });
        assert_eq!(result.ok(), expected);
        assert!(sent.iter().all(|frame| {
            !frame["method"]
                .as_str()
                .expect("method")
                .starts_with("session/")
        }));
    }
}

#[test]
fn turn_metadata_must_belong_to_the_active_session() {
    for (id, accepted) in [("s", true), ("another", false)] {
        let mut sent = Vec::new();
        let mut g = fixture(&mut sent);
        g.io.frames.insert(4,json!({"jsonrpc":"2.0","method":"_x.ai/session_notification","params":{"sessionId":id,"update":{"sessionUpdate":"turn_completed"}}}));
        let result = cli_backend(&choice(), g).answer("question", &AtomicBool::new(false), |_| {});
        assert_eq!(result.is_ok(), accepted);
    }
}
