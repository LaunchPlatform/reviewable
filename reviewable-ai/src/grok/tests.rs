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
    sessions: VecDeque<String>,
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
    fn bind_session(&mut self, id: &str) {
        super::remember(&mut self.sessions, id);
    }
    fn sessions(&self) -> &VecDeque<String> {
        &self.sessions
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
            sessions: VecDeque::new(),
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
            sessions: VecDeque::new(),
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
        let mut sent = Vec::new();
        let io = Fake {
            sent: &mut sent,
            sessions: VecDeque::new(),
            proofs: VecDeque::new(),
            frames: VecDeque::from([
                reply(
                    1,
                    &json!({"protocolVersion":1,"agentCapabilities":{},"authMethods":[{"id":"grok.com"}]}),
                ),
                reply(3, &json!({"auth_url":url,"mode":"loopback"})),
                reply(2, &json!({})),
                reply(100, &json!({"methodId":method})),
                reply(101, &json!({"on_demand_enabled":metered,"config":config})),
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

fn notice(method: &str, params: &Value) -> Value {
    json!({"jsonrpc":"2.0","method":method,"params":params})
}

fn reply(id: u64, result: &Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn login_frames(url: &str) -> VecDeque<Value> {
    VecDeque::from([
        reply(
            1,
            &json!({"protocolVersion":1,"agentCapabilities":{},"authMethods":[{"id":"grok.com"}]}),
        ),
        reply(3, &json!({"auth_url":url,"mode":"loopback"})),
        reply(2, &json!({})),
        reply(100, &json!({"methodId":"grok.com"})),
        reply(
            101,
            &json!({"on_demand_enabled":false,"config":{"creditUsagePercent":10.0}}),
        ),
    ])
}

fn sign_in(frames: VecDeque<Value>) -> Result<(f64, String)> {
    let mut sent = Vec::new();
    let mut grok = Grok {
        io: Fake {
            frames,
            proofs: VecDeque::new(),
            sent: &mut sent,
            sessions: VecDeque::new(),
        },
        ready: None,
        usage: crate::provider::InputUsage::default(),
    };
    let mut opened = String::new();
    let used = grok.login(&AtomicBool::new(false), |url| {
        opened = url.to_owned();
        Ok(())
    })?;
    Ok((used, opened))
}

#[test]
fn sign_in_opens_the_published_oauth2_authorize_endpoint() {
    let url = "https://auth.x.ai/oauth2/authorize?state=example";
    assert_eq!(sign_in(login_frames(url)), Ok((10.0, url.to_owned())));
    for other in [
        "https://auth.x.ai.invalid/oauth2/authorize",
        "https://auth.x.ai/oauth2/authorize/other",
        "https://auth.x.ai/oauth2/token",
        "http://auth.x.ai/oauth2/authorize",
    ] {
        assert_eq!(sign_in(login_frames(other)), Err(super::INVALID), "{other}");
    }
}

fn background_notices() -> [Value; 5] {
    [
        notice("_x.ai/mcp/servers_updated", &json!({"mcpServers":[]})),
        notice(
            "_x.ai/models/update",
            &json!({"currentModelId":"m","availableModels":[]}),
        ),
        notice("_x.ai/settings/update", &json!({"sharing_enabled":null})),
        notice(
            "_x.ai/announcements/update",
            &json!({"gen":1,"announcements":[]}),
        ),
        notice(
            "_x.ai/sessions/changed",
            &json!({"upserted":[{"sessionId":"s","activity":"working"}],"removed":[]}),
        ),
    ]
}

#[test]
fn background_notices_can_precede_any_sign_in_or_turn_reply() {
    let url = "https://auth.x.ai/authorize";
    for event in background_notices() {
        for index in 0..5 {
            let mut frames = login_frames(url);
            frames.insert(index, event.clone());
            assert_eq!(
                sign_in(frames),
                Ok((10.0, url.to_owned())),
                "{event} at {index}"
            );
        }
        for index in 0..7 {
            let mut sent = Vec::new();
            let mut grok = fixture(&mut sent);
            grok.io.frames.insert(index, event.clone());
            let answer =
                cli_backend(&choice(), grok).answer("question", &AtomicBool::new(false), |_| {});
            assert_eq!(answer, Ok("answer λ".to_owned()), "{event} at {index}");
        }
    }
}

fn roster(entry: &Value) -> Value {
    notice(
        "_x.ai/sessions/changed",
        &json!({"upserted":[entry],"removed":[]}),
    )
}

#[test]
fn mcp_servers_denied_access_and_unknown_or_endless_notices_stop_sign_in() {
    use super::{BILLING, INVALID, TOOLS};
    let url = "https://auth.x.ai/authorize";
    let mut frames = login_frames(url);
    for _ in 0..64 {
        frames.insert(2, background_notices()[0].clone());
    }
    assert_eq!(sign_in(frames), Ok((10.0, url.to_owned())));
    for (event, count, error) in [
        (
            notice(
                "_x.ai/mcp/servers_updated",
                &json!({"mcpServers":[{"name":"tools"}]}),
            ),
            1,
            TOOLS,
        ),
        (notice("_x.ai/mcp/servers_updated", &json!({})), 1, INVALID),
        (notice("_x.ai/unknown", &json!({})), 1, INVALID),
        (
            notice("_x.ai/settings/update", &json!({"allow_access":false})),
            1,
            BILLING,
        ),
        (roster(&json!({"sessionId":"s","yolo":true})), 1, TOOLS),
        (
            roster(&json!({"sessionId":"s","activity":"needs_input"})),
            1,
            TOOLS,
        ),
        (background_notices()[0].clone(), 65, INVALID),
    ] {
        for index in 0..5 {
            let mut frames = login_frames(url);
            for _ in 0..count {
                frames.insert(index, event.clone());
            }
            assert_eq!(sign_in(frames), Err(error), "{event} at {index}");
        }
        let mut sent = Vec::new();
        let mut grok = fixture(&mut sent);
        for _ in 0..count {
            grok.io.frames.insert(4, event.clone());
        }
        let answer =
            cli_backend(&choice(), grok).answer("question", &AtomicBool::new(false), |_| {});
        assert_eq!(answer, Err(error), "{event} mid-turn");
    }
}

#[test]
fn background_notices_between_chunks_share_one_limit_per_turn() {
    let mut sent = Vec::new();
    let mut grok = fixture(&mut sent);
    for index in [5, 4] {
        for _ in 0..40 {
            grok.io
                .frames
                .insert(index, background_notices()[4].clone());
        }
    }
    let answer = cli_backend(&choice(), grok).answer("question", &AtomicBool::new(false), |_| {});
    assert_eq!(answer, Err(super::INVALID));
}

fn session_notices(session: &str) -> [Value; 6] {
    [
        progress(Some(session)),
        notice(
            "_x.ai/mcp_initialized",
            &json!({"sessionId":session,"mcpToolCount":0,"elapsedMs":0}),
        ),
        notice(
            "_x.ai/queue/changed",
            &json!({"sessionId":session,"entries":[{"id":"p","kind":"prompt","text":"q","position":0}]}),
        ),
        notice(
            "_x.ai/queue/changed",
            &json!({"sessionId":session,"entries":[],"runningPromptId":"p","runningKind":"prompt"}),
        ),
        notice(
            "_x.ai/session/prompt_complete",
            &json!({"sessionId":session,"promptId":"p","stopReason":"end_turn"}),
        ),
        notice(
            "_x.ai/session_notification",
            &json!({"sessionId":session,"update":{"sessionUpdate":"last_turn_summary","summary":"s"}}),
        ),
    ]
}

#[test]
fn late_session_notices_belong_only_to_the_bound_session() {
    for (session, expected) in [
        ("s", Ok("answer λ".to_owned())),
        ("another", Err(super::INVALID)),
    ] {
        for event in session_notices(session) {
            for index in [2, 4] {
                let mut sent = Vec::new();
                let mut grok = fixture(&mut sent);
                grok.io.frames.insert(index, event.clone());
                let answer = cli_backend(&choice(), grok).answer(
                    "question",
                    &AtomicBool::new(false),
                    |_| {},
                );
                assert_eq!(answer, expected, "{event} at {index}");
            }
        }
    }
}

#[test]
fn mcp_tools_extra_prompts_and_refused_models_stop_the_turn() {
    for event in [
        notice(
            "_x.ai/mcp_initialized",
            &json!({"sessionId":"s","mcpToolCount":3,"elapsedMs":0}),
        ),
        notice(
            "_x.ai/queue/changed",
            &json!({"sessionId":"s","entries":[{"kind":"prompt"},{"kind":"prompt"}]}),
        ),
        notice(
            "_x.ai/queue/changed",
            &json!({"sessionId":"s","entries":[{"kind":"prompt"}],"runningKind":"prompt"}),
        ),
        notice(
            "_x.ai/queue/changed",
            &json!({"sessionId":"s","entries":[],"runningKind":"scheduled"}),
        ),
        notice(
            "_x.ai/session/setup",
            &json!({"method":"session/new","phase":"model_not_allowed","sessionId":"s"}),
        ),
    ] {
        let mut sent = Vec::new();
        let mut grok = fixture(&mut sent);
        grok.io.frames.insert(4, event.clone());
        let answer =
            cli_backend(&choice(), grok).answer("question", &AtomicBool::new(false), |_| {});
        assert_eq!(answer, Err(super::INVALID), "{event}");
    }
}

/// Run two turns in sessions `first` and `second`, then a third in `s`.
fn third_turn(index: usize, event: Value) -> Result<String> {
    let mut sent = Vec::new();
    let mut grok = fixture(&mut sent);
    let turn: Vec<Value> = grok.io.frames.iter().cloned().collect();
    grok.io.frames.insert(index, event);
    for earlier in ["second", "first"] {
        grok.io.proofs.extend([eligible(), eligible()]);
        for frame in turn.iter().rev() {
            let renamed = frame
                .to_string()
                .replace(r#""sessionId":"s""#, &format!(r#""sessionId":"{earlier}""#));
            grok.io
                .frames
                .push_front(serde_json::from_str(&renamed).unwrap());
        }
    }
    let cancel = AtomicBool::new(false);
    for _ in 0..2 {
        cli_backend(&choice(), &mut grok)
            .answer("question", &cancel, |_| {})
            .map_err(|_| "An earlier turn failed.")?;
    }
    cli_backend(&choice(), &mut grok).answer("question", &cancel, |_| {})
}

#[test]
fn earlier_sessions_may_finish_their_summaries_during_a_later_turn() {
    for earlier in ["first", "second"] {
        let title = notice(
            "_x.ai/session_notification",
            &json!({"sessionId":earlier,"update":{"sessionUpdate":"session_summary_generated"}}),
        );
        for event in session_notices(earlier).into_iter().chain([title]) {
            for index in [1, 2, 4] {
                assert_eq!(
                    third_turn(index, event.clone()).as_deref(),
                    Ok("answer λ"),
                    "{event} at {index}"
                );
            }
        }
        let mut stray = chunk("stray");
        stray["params"]["sessionId"] = json!(earlier);
        let mut tool = stray.clone();
        tool["params"]["update"]["sessionUpdate"] = json!("tool_call");
        for event in [stray, tool] {
            assert_eq!(third_turn(4, event), Err(super::INVALID));
        }
    }
    assert_eq!(
        third_turn(4, session_notices("another")[5].clone()),
        Err(super::INVALID)
    );
}

#[test]
fn sign_in_waits_briefly_for_billing_settings() {
    const UNKNOWN: &str = "Grok on-demand billing is enabled or unknown. Sending is disabled.";
    let url = "https://auth.x.ai/oauth2/authorize";
    let pending = json!({"config":{"creditUsagePercent":10.0}});
    let known = json!({"on_demand_enabled":false,"subscription_tier":"SuperGrok","config":{"creditUsagePercent":10.0}});
    let metered = json!({"on_demand_enabled":true,"config":{"creditUsagePercent":10.0}});
    let with = |replies: &[Value]| {
        let mut frames = login_frames(url);
        frames.pop_back();
        frames.extend(replies.iter().map(|r| reply(101, r)));
        sign_in(frames)
    };
    assert_eq!(
        with(&[pending.clone(), pending.clone(), known.clone()]),
        Ok((10.0, url.to_owned()))
    );
    assert_eq!(with(&[metered, known]), Err(UNKNOWN));
    let settled = json!({"subscription_tier":"SuperGrok","config":{"creditUsagePercent":10.0}});
    assert_eq!(with(&[settled]), Err(UNKNOWN));
    assert_eq!(with(&vec![pending; 30]), Err(UNKNOWN));
}
