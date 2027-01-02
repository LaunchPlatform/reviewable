//! Synthetic transcripts from the App Server v2 schema. No CLI login or network.
use super::{Client, Result, Wire};
use crate::{Backend, CliModelChoice, CliProvider, cli_backend};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
struct Fixture {
    sent: Vec<Value>,
    replies: VecDeque<Value>,
}
impl Wire for &mut Fixture {
    fn cwd(&self) -> Result<&str> {
        Ok("/isolated")
    }
    fn verified(&self) -> bool {
        true
    }
    fn send(&mut self, v: &Value, _: &AtomicBool) -> Result<()> {
        self.sent.push(v.clone());
        Ok(())
    }
    fn read(&mut self, cancel: &AtomicBool) -> Result<Value> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        self.replies.pop_front().ok_or("EOF")
    }
    fn interrupt(&mut self, v: &Value) {
        self.sent.push(v.clone());
    }
}

fn transcript() -> Fixture {
    Fixture {
        sent: vec![],
        replies: VecDeque::from([
            json!({"id":1,"result":{"userAgent":"reviewable/0.172.0-alpha.2 (Linux)", "codexHome":"/isolated"}}),
            json!({"id":2,"result":{"account":{"type":"chatgpt","planType":"pro"},"userId":"user"}}),
            json!({"id":3,"result":{"accountId":"team","ordinaryUsageAllowed":true,"rateLimits":{"planType":"pro","primary":{"usedPercent":10},"secondary":null,"spendControlReached":false}}}),
            json!({"id":4,"result":{"data":[{"model":"hidden","hidden":true}],"nextCursor":"next"}}),
            json!({"id":5,"result":{"data":[{"model":"selected","hidden":false}]}}),
            json!({"id":6,"result":{"cwd":"/isolated","instructionSources":[],"thread":{"id":"thread","model":"selected","cliVersion":"0.172.0-alpha.2","cwd":"/isolated","ephemeral":true,"modelProvider":"openai"},"model":"selected","modelProvider":"openai","sandbox":{"type":"readOnly","networkAccess":false},"approvalPolicy":"never"}}),
            json!({"id":7,"result":{"turn":{"id":"turn"}}}),
            json!({"method":"item/agentMessage/delta","params":{"threadId":"thread","turnId":"turn","itemId":"assistant","delta":"λ"}}),
            json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}),
        ]),
    }
}
fn choice() -> CliModelChoice {
    CliModelChoice {
        provider: CliProvider::Codex,
        account: r#"["user","team"]"#.into(),
        model: "selected".into(),
    }
}
#[test]
fn sends_only_to_selected_ephemeral_thread() {
    let mut f = transcript();
    let mut text = String::new();
    let answer = cli_backend(&choice(), Client::new(&mut f)).answer(
        "private",
        &AtomicBool::new(false),
        |s| text.push_str(s),
    );
    assert_eq!(answer.unwrap(), "λ");
    assert_eq!(text, "λ");
    let turn = f.sent.pop().unwrap();
    assert_eq!(turn["method"], "turn/start");
    assert_eq!(turn["params"]["input"][0]["text"], "private");
    assert!(!format!("{:?}", f.sent).contains("private"));
    assert_eq!(f.sent.last().unwrap()["params"]["sandbox"], "read-only");
}

#[test]
fn stale_or_ineligible_destinations_never_receive_input() {
    for (index, path, value) in [
        (1, "/result/account/type", json!("apiKey")),
        (1, "/result/userId", json!("other")),
        (2, "/result/accountId", json!("other")),
        (2, "/result/ordinaryUsageAllowed", Value::Null),
        (2, "/result/rateLimits/primary/usedPercent", json!(100)),
        (4, "/result/data/0/hidden", json!(true)),
        (5, "/result/model", json!("fallback")),
        (5, "/result/sandbox/networkAccess", json!(true)),
    ] {
        let mut f = transcript();
        *f.replies[index].pointer_mut(path).unwrap() = value;
        let answer = cli_backend(&choice(), Client::new(&mut f)).answer(
            "private",
            &AtomicBool::new(false),
            |_| panic!("unexpected output"),
        );
        assert!(answer.is_err(), "accepted {path}");
        assert!(
            !format!("{:?}", f.sent).contains("private"),
            "leaked via {path}"
        );
    }
}

#[test]
fn cancellation_and_stale_deltas_interrupt_the_right_turn() {
    for id in ["turn", "other"] {
        let mut f = transcript();
        f.replies[7]["params"]["turnId"] = json!(id);
        let flag = AtomicBool::new(false);
        let result = cli_backend(&choice(), Client::new(&mut f))
            .answer("input", &flag, |_| flag.store(true, Ordering::Relaxed));
        assert!(result.is_err());
        assert_eq!(flag.load(Ordering::Relaxed), id == "turn");
        let stop = f.sent.last().unwrap();
        assert_eq!(stop["method"], "turn/interrupt");
        assert_eq!(stop["params"]["turnId"], "turn");
    }
}

#[test]
fn login_requires_the_official_origin_and_matching_completion() {
    for (host, id) in [
        ("auth.openai.com", "abc"),
        ("auth.openai.com.invalid", "abc"),
        ("auth.openai.com", "stale"),
    ] {
        let mut f = Fixture {
            sent: vec![],
            replies: VecDeque::from([
                json!({"id":1,"result":{"userAgent":"reviewable/0.172.0-alpha.2 (Linux)", "codexHome":"/isolated"}}),
                json!({"id":2,"result":{"type":"chatgpt","loginId":"abc","authUrl":format!("https://{host}/oauth/authorize")}}),
                json!({"method":"account/login/completed","params":{"loginId":id,"success":true}}),
            ]),
        };
        let mut opened = false;
        let result = Client::new(&mut f).login(&AtomicBool::new(false), |_| {
            opened = true;
            Ok(())
        });
        assert_eq!(opened, host == "auth.openai.com");
        assert_eq!(result.is_ok(), opened && id == "abc");
    }
}

#[test]
fn reject_startup_changes_before_disclosure() {
    for (index, path, value) in [
        (5, "/result/thread/cwd", json!("/checkout")),
        (5, "/result/cwd", json!("/checkout")),
        (5, "/result/thread/cliVersion", Value::Null),
        (5, "/result/thread/cliVersion", json!("0.0.1")),
        (5, "/result/thread/cliVersion", json!("0.180.0")),
        (5, "/result/instructionSources", json!(["AGENTS.md"])),
        (5, "/result/thread/model", json!("fallback")),
        (2, "/result/rateLimits/spendControlReached", json!(true)),
        (
            2,
            "/result/rateLimits/secondary",
            json!({"usedPercent":"unknown"}),
        ),
    ] {
        let mut f = transcript();
        *f.replies[index].pointer_mut(path).unwrap() = value;
        assert!(
            cli_backend(&choice(), Client::new(&mut f))
                .answer("private", &AtomicBool::new(false), |_| {})
                .is_err(),
            "accepted {path}"
        );
        assert!(!format!("{:?}", f.sent).contains("private"));
    }
}

#[test]
fn invalidate_discovery_on_changed_quota_or_models() {
    for method in [
        "account/rateLimits/updated",
        "model/availabilityChanged",
        "configWarning",
    ] {
        let mut f = transcript();
        f.replies.insert(5, json!({"method":method,"params":{}}));
        assert!(
            cli_backend(&choice(), Client::new(&mut f))
                .answer("private", &AtomicBool::new(false), |_| {})
                .is_err(),
            "accepted {method}"
        );
        assert!(!format!("{:?}", f.sent).contains("private"));
    }
}

#[test]
fn probe_checks_live_version_and_isolated_home_before_login() {
    for (version, home, valid) in [
        ("0.172.0-alpha.2", "/isolated", true),
        ("0.180.0", "/isolated", true),
        ("0.180.0", "/outside", false),
        ("0.180.0-beta", "/isolated", true),
        ("0.192.0", "/isolated", true),
        ("", "/isolated", false),
    ] {
        let mut f = Fixture::default();
        f.replies.push_back(json!({"id":1,"result":{
            "userAgent":format!("reviewable/{version} (Linux)"),
            "codexHome":home
        }}));
        let mut client = Client::new(&mut f);
        assert_eq!(client.probe(&AtomicBool::new(false)).is_ok(), valid);
        assert_eq!(client.initialized, valid);
        assert_eq!(f.sent.len(), 2);
        assert_eq!(f.sent[1]["method"], "initialized");
    }
}

#[test]
fn login_notifications_may_precede_only_the_first_identity() {
    let cancel = AtomicBool::new(false);
    for method in ["account/updated", "account/rateLimits/updated"] {
        let mut f = Fixture {
            sent: vec![],
            replies: VecDeque::from([
                json!({"id":1,"result":{"userAgent":"reviewable/0.172.0-alpha.2 (Linux)", "codexHome":"/isolated"}}),
                json!({"id":2,"result":{"type":"chatgpt","loginId":"abc","authUrl":"https://auth.openai.com/oauth/authorize"}}),
                json!({"method":"account/login/completed","params":{"loginId":"abc","success":true}}),
                json!({"method":method}),
                json!({"id":3,"result":{"account":{"type":"chatgpt","planType":"pro"},"userId":"user"}}),
                json!({"id":4,"result":{"accountId":"team","ordinaryUsageAllowed":true,"rateLimits":{"planType":"pro","primary":{"usedPercent":10},"spendControlReached":false}}}),
                json!({"method":method}),
                json!({"id":5,"result":{}}),
            ]),
        };
        let mut client = Client::new(&mut f);
        client.login(&cancel, |_| Ok(())).expect("login");
        assert_eq!(
            client.identity(&cancel).expect("first identity"),
            choice().account
        );
        assert!(client.call("model/list", &json!({}), &cancel).is_err());
    }
}

#[test]
fn startup_status_only_allows_disabled_remote_control() {
    for status in ["disabled", "connected", "connecting", "unknown"] {
        let mut f = transcript();
        f.replies.insert(
            1,
            json!({"method":"remoteControl/status/changed","params":{"status":status}}),
        );
        let result = cli_backend(&choice(), Client::new(&mut f)).answer(
            "private",
            &AtomicBool::new(false),
            |_| {},
        );
        assert_eq!(result.is_ok(), status == "disabled");
        assert_eq!(
            f.sent.iter().any(|msg| msg["method"] == "turn/start"),
            status == "disabled"
        );
    }
}

#[test]
fn sandbox_warning_blocks_login_with_specific_guidance() {
    let mut f = transcript();
    f.replies.insert(1,json!({"method":"configWarning","params":{
        "summary":"Codex's Linux sandbox uses bubblewrap and needs access to create user namespaces."
    }}));
    let cancel = AtomicBool::new(false);
    let mut client = Client::new(&mut f);
    client
        .probe(&cancel)
        .expect("successful handshake before warning");
    let result = client.login(&cancel, |_| panic!("unexpected login"));
    assert!(result.unwrap_err().contains("user namespaces"));
}

#[test]
fn discovery_errors_name_the_failed_step_without_echoing_private_rpc_data() {
    for (index, step) in [
        (1, "account/read"),
        (2, "account/rateLimits/read"),
        (3, "model/list"),
    ] {
        let mut f = transcript();
        f.replies[index] = json!({"id":index+1,"error":{"code":-1,"message":"private token"}});
        let result = cli_backend(&choice(), Client::new(&mut f)).answer(
            "private",
            &AtomicBool::new(false),
            |_| {},
        );
        let err = result.unwrap_err();
        assert!(err.contains(step), "{err}");
        assert!(!err.contains("private"));
        assert!(!f.sent.iter().any(|m| m["method"] == "turn/start"));
    }
}

#[test]
fn compatible_newer_cli_accepts_app_list_refresh_during_browser_login() {
    let cancel = AtomicBool::new(false);
    for index in [1, 2] {
        let mut f = Fixture::default();
        f.replies.extend([
            json!({"id":1,"result":{"userAgent":"reviewable/0.180.0 (Linux)","codexHome":"/isolated","platformFamily":"unix"}}),
            json!({"id":2,"result":{"type":"chatgpt","loginId":"abc","authUrl":"https://auth.openai.com/oauth/authorize"}}),
            json!({"method":"account/login/completed","params":{"loginId":"abc","success":true}}),
        ]);
        f.replies.insert(
            index,
            json!({"method":"app/list/updated","params":{"data":[]}}),
        );
        let mut opened = false;
        Client::new(&mut f)
            .login(&cancel, |_| {
                opened = true;
                Ok(())
            })
            .unwrap();
        assert!(opened);
    }
}

#[test]
fn alternate_user_agent_preserves_a_caller_observed_version() {
    let mut f = transcript();
    f.replies[0]["result"]["userAgent"] = json!("codex-desktop (Linux)");
    let mut client = Client::new(&mut f);
    client.version = Some("other-build".into());
    let result = cli_backend(&choice(), client).answer("private", &AtomicBool::new(false), |_| {});
    assert_eq!(result, Err(super::SCOPE));
    assert!(!f.sent.iter().any(|msg| msg["method"] == "turn/start"));
}

#[test]
fn turn_start_accepts_matching_early_start_and_metadata_warning() {
    let mut f = transcript();
    f.replies.insert(6,json!({"method":"warning","params":{"threadId":"thread","message":"Model metadata for `selected` not found. Defaulting to fallback metadata; this can degrade performance and cause issues."}}));
    f.replies.insert(7,json!({"method":"thread/status/changed","params":{"threadId":"thread","status":{"type":"active"}}}));
    f.replies.insert(8,json!({"method":"turn/started","params":{"threadId":"thread","turn":{"id":"turn","status":"inProgress"}}}));
    let mut text = String::new();
    let result = cli_backend(&choice(), Client::new(&mut f)).answer(
        "private",
        &AtomicBool::new(false),
        |chunk| text.push_str(chunk),
    );
    assert_eq!(result.as_deref(), Ok("λ"));
    assert_eq!(text, "λ");
    assert_eq!(
        f.sent
            .iter()
            .filter(|m| m["method"] == "turn/start")
            .count(),
        1
    );
}

#[test]
fn turn_start_rejects_mismatched_and_unknown_events_without_leaking_content() {
    for (event, expected) in [
        (
            json!({"method":"turn/started","params":{"threadId":"thread","turn":{"id":"other"}}}),
            "Codex turn/start rejected a mismatched turn/started.",
        ),
        (
            json!({"method":"turn/started","params":{"threadId":"other","turn":{"id":"turn"}}}),
            "Codex turn/start rejected a mismatched turn/started.",
        ),
        (
            json!({"method":"warning","params":{"message":"private"}}),
            "Codex turn/start received an unexpected warning.",
        ),
        (
            json!({"method":"private/secret"}),
            "Codex turn/start received an unknown notification.",
        ),
        (
            json!({"method":"item/started","params":{"item":{"type":"commandExecution"}}}),
            "Codex turn/start received unexpected item/started.",
        ),
        (
            json!({"id":32,"result":{}}),
            "Codex turn/start received a mismatched response ID.",
        ),
        (
            json!({"id":7,"result":{"turn":{}}}),
            "Codex turn/start received a malformed result.",
        ),
    ] {
        let mut f = transcript();
        f.replies.insert(6, event);
        assert_eq!(
            cli_backend(&choice(), Client::new(&mut f))
                .answer("private", &AtomicBool::new(false), |_| panic!(
                    "unexpected text"
                ))
                .unwrap_err(),
            expected
        );
    }
}

#[test]
fn turn_start_missing_optional_code_host_keeps_text_only_turn() {
    let warning = json!({"method":"warning","params":{"threadId":"thread","message":"Code Mode is unavailable because failed to spawn code-mode host /nix/store/example/bin/codex-code-mode-host: host executable was not found. Code mode will fail closed; enable `features.code_mode_host` and install `codex-code-mode-host`."}});
    for index in [6, 7] {
        let mut f = transcript();
        f.replies.insert(index, warning.clone());
        let result = cli_backend(&choice(), Client::new(&mut f)).answer(
            "private",
            &AtomicBool::new(false),
            |_| {},
        );
        assert_eq!(result.as_deref(), Ok("λ"));
    }
    let mut other = warning;
    other["params"]["threadId"] = json!("another");
    let mut f = transcript();
    f.replies.insert(6, other);
    let error = cli_backend(&choice(), Client::new(&mut f))
        .answer("private", &AtomicBool::new(false), |_| {
            panic!("unexpected text")
        })
        .unwrap_err();
    assert_eq!(error, "Codex turn/start received an unexpected warning.");
}

#[test]
fn failed_turn_start_cannot_be_overridden_by_later_text() {
    for turn in [
        json!({"id":"turn","status":"failed"}),
        json!({"id":"turn","status":"inProgress","error":{"message":"secret"}}),
    ] {
        for position in ["reply", "before", "after"] {
            let mut f = transcript();
            if position == "reply" {
                f.replies[6]["result"]["turn"] = turn.clone();
            } else {
                f.replies.insert(
                    if position == "before" { 6 } else { 7 },
                    json!({"method":"turn/started","params":{"threadId":"thread","turn":turn}}),
                );
            }
            let mut text = String::new();
            let result = cli_backend(&choice(), Client::new(&mut f)).answer(
                "private",
                &AtomicBool::new(false),
                |s| text.push_str(s),
            );
            assert_eq!(
                result.unwrap_err(),
                "Codex turn/start reported a failed or inactive turn."
            );
            assert_eq!(text, "");
        }
    }
}

#[test]
fn rpc_error_after_announced_turn_is_not_retryable() {
    let mut f = transcript();
    f.replies[6] = json!({"id":7,"error":{"code":-32001,"message":"private"}});
    f.replies.insert(6,json!({"method":"turn/started","params":{"threadId":"thread","turn":{"id":"turn","status":"inProgress"}}}));
    let mut client = Client::new(&mut f);
    let error = cli_backend(&choice(), &mut client)
        .answer("private", &AtomicBool::new(false), |_| {
            panic!("unexpected text")
        })
        .unwrap_err();
    assert_eq!(
        error,
        "Codex turn/start received a contradictory error response."
    );
    assert_eq!(client.rejection, None);
}

#[test]
fn delayed_thread_started_can_follow_both_rpc_responses() {
    for id in ["thread", "other"] {
        let mut f = transcript();
        let mut thread = f.replies[5]["result"]["thread"].clone();
        thread["id"] = json!(id);
        f.replies.insert(
            7,
            json!({"method":"thread/started","params":{"thread":thread}}),
        );
        let result = cli_backend(&choice(), Client::new(&mut f)).answer(
            "private",
            &AtomicBool::new(false),
            |_| {},
        );
        if id == "thread" {
            assert_eq!(result.as_deref(), Ok("λ"));
        } else {
            assert!(result.is_err());
        }
    }
}

#[test]
fn server_request_cannot_impersonate_discovery_response() {
    let mut f = transcript();
    f.replies[1]["method"] = json!("account/updated");
    let result = cli_backend(&choice(), Client::new(&mut f)).answer(
        "private",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(result.is_err());
    assert!(!f.sent.iter().any(|v| v["method"] == "turn/start"));
}

#[test]
fn thread_announcements_cannot_contradict_the_destination() {
    for index in [5, 6, 7] {
        for (key, value) in [
            ("model", json!("fallback")),
            ("modelProvider", json!("other")),
            ("cwd", json!("/other")),
            ("ephemeral", json!(false)),
        ] {
            let mut f = transcript();
            let mut thread = f.replies[5]["result"]["thread"].clone();
            thread[key] = value;
            f.replies.insert(
                index,
                json!({"method":"thread/started","params":{"thread":thread}}),
            );
            let result = cli_backend(&choice(), Client::new(&mut f)).answer(
                "private",
                &AtomicBool::new(false),
                |_| {},
            );
            assert!(result.is_err(), "{key} at {index}");
            if index == 5 {
                assert!(!f.sent.iter().any(|v| v["method"] == "turn/start"));
            }
        }
    }
}

#[test]
fn reasoning_and_usage_are_scoped_and_never_streamed_as_answers() {
    for method in [
        "item/reasoning/summaryTextDelta",
        "item/reasoning/summaryPartAdded",
        "item/reasoning/textDelta",
        "thread/tokenUsage/updated",
    ] {
        for id in ["turn", "other"] {
            let mut f = transcript();
            f.replies.insert(7,json!({"method":method,"params":{"threadId":"thread","turnId":id,"delta":"hidden"}}));
            let mut text = String::new();
            let result = cli_backend(&choice(), Client::new(&mut f)).answer(
                "private",
                &AtomicBool::new(false),
                |s| text.push_str(s),
            );
            if id == "turn" {
                assert_eq!(result.as_deref(), Ok("λ"));
                assert_eq!(text, "λ");
            } else {
                assert!(result.is_err());
                assert_eq!(text, "");
            }
        }
    }
}

#[test]
fn mcp_startup_progress_can_straddle_thread_and_turn_responses() {
    // The desktop trace had thread/started and then MCP progress before turn/start replied.
    for (index, status) in [
        (6, "starting"),
        (7, "ready"),
        (5, "failed"),
        (8, "cancelled"),
    ] {
        let mut f = transcript();
        let thread = f.replies[5]["result"]["thread"].clone();
        f.replies.insert(
            index,
            json!({"method":"thread/started","params":{"thread":thread}}),
        );
        f.replies.insert(
            index + 1,
            json!({"method":"mcpServer/startupStatus/updated","params":{
                "threadId":"thread","name":"fixture","status":status
            }}),
        );
        let mut text = String::new();
        let result = cli_backend(&choice(), Client::new(&mut f)).answer(
            "private",
            &AtomicBool::new(false),
            |chunk| text.push_str(chunk),
        );
        assert_eq!(result.as_deref(), Ok("λ"));
        assert_eq!(text, "λ");
        assert_eq!(
            f.sent
                .iter()
                .filter(|m| m["method"] == "turn/start")
                .count(),
            1
        );
    }
}

#[test]
fn mcp_progress_requires_scope_and_never_authorizes_tools() {
    let method = "mcpServer/startupStatus/updated";
    for event in [
        json!({"method":method,"params":{"name":"fixture","status":"starting","threadId":"other"}}),
        json!({"method":method,"params":{"name":"fixture","status":"ready"}}),
        json!({"method":method,"params":{"status":"starting","threadId":"thread"}}),
        json!({"method":method,"params":{"name":"fixture","status":"private","threadId":"thread"}}),
        json!({"method":method,"params":{"name":"fixture","status":"ready","threadId":"thread","turnId":"other"}}),
        json!({"method":method,"params":{"name":"fixture","status":"failed","threadId":"thread","error":{}}}),
        json!({"id":7,"method":method,"params":{"name":"fixture","status":"ready","threadId":"thread"}}),
        json!({"method":"mcpServer/event/stream/notification","params":{"threadId":"thread"}}),
        json!({"method":"item/mcpToolCall/progress","params":{"threadId":"thread","turnId":"turn"}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"type":"mcpToolCall"}}}),
    ] {
        for index in [6, 7] {
            let mut f = transcript();
            f.replies.insert(index, event.clone());
            let error = cli_backend(&choice(), Client::new(&mut f))
                .answer("private", &AtomicBool::new(false), |_| {
                    panic!("unexpected answer")
                })
                .unwrap_err();
            assert!(!error.contains("private"));
        }
    }
}

#[test]
fn effort_must_still_be_offered_by_the_selected_model() {
    for effort in [Some("high"), Some("low"), None] {
        let mut f = transcript();
        f.replies[4]["result"]["data"][0]["supportedReasoningEfforts"] =
            json!([{"reasoningEffort":"high"}]);
        let mut client = Client::new(&mut f);
        client.effort = effort.map(str::to_owned);
        let result =
            cli_backend(&choice(), client).answer("private", &AtomicBool::new(false), |_| {});
        if effort == Some("low") {
            assert!(result.is_err());
            assert!(!f.sent.iter().any(|v| v["method"] == "thread/start"));
        } else {
            assert_eq!(result.unwrap(), "λ");
            assert_eq!(
                f.sent.last().unwrap()["params"].get("effort"),
                effort.map(|_| json!("high")).as_ref()
            );
        }
    }
}

#[test]
fn unavailable_effort_default_never_becomes_a_request_override() {
    for advertised in [Value::Null, json!("xhigh"), json!("unknown")] {
        let mut f = transcript();
        let model = &mut f.replies[4]["result"]["data"][0];
        model["supportedReasoningEfforts"] = json!([
            {"reasoningEffort":"low"}, {"reasoningEffort":"unknown"}, {"reasoningEffort":"low"}
        ]);
        model["defaultReasoningEffort"] = advertised;
        let mut client = Client::new(&mut f);
        client.current(&AtomicBool::new(false)).unwrap();
        let options = &client.efforts["selected"];
        assert_eq!(options.levels, ["low"]);
        assert!(options.default.is_none());
    }
}

#[test]
fn reports_current_turn_usage_instead_of_the_thread_total() {
    let mut f = transcript();
    f.replies.insert(7,json!({"method":"thread/tokenUsage/updated","params":{"threadId":"thread","turnId":"turn","tokenUsage":{"last":{"inputTokens":55,"cachedInputTokens":34},"total":{"inputTokens":100}}}}));
    let mut client = Client::new(&mut f);
    cli_backend(&choice(), &mut client)
        .answer("question", &AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(client.usage.input, Some(55));
    assert_eq!(client.usage.cached, Some(34));
}

// Global skill catalog invalidations can arrive before account/read replies
// and between the final text delta and turn/completed.
fn skills_changed_at(index: usize) {
    let mut f = transcript();
    f.replies
        .insert(index, json!({"method":"skills/changed","params":{}}));
    let answer = cli_backend(&choice(), Client::new(&mut f)).answer(
        "private",
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(answer.as_deref(), Ok("λ"));
    assert!(f.replies.is_empty());
}

#[test]
fn skills_changed_during_account_read() {
    skills_changed_at(1);
}

#[test]
fn skills_changed_during_stream() {
    skills_changed_at(8);
}

#[test]
fn skills_changed_request_is_still_rejected_before_sending_code() {
    let mut f = transcript();
    f.replies
        .insert(1, json!({"method":"skills/changed","id":2,"params":{}}));
    let answer = cli_backend(&choice(), Client::new(&mut f)).answer(
        "private",
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(
        answer.unwrap_err(),
        "Codex sent an unexpected server request."
    );
    assert!(!f.sent.iter().any(|m| m["method"] == "turn/start"));
}
