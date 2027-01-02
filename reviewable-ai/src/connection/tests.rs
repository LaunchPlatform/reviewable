//! Exercise real pipes, login, discovery, revalidation and two independent
//! prompts in the same process. No credentials or network are involved.
use super::*;
use crate::installation::Checkout;
use std::{fs, os::unix::fs::PermissionsExt};
pub(crate) const CODEX: &str = r#"
read -r init
echo '{"id":1,"result":{"futureField":true,"userAgent":"reviewable/0.191.0-beta.1 (Linux)","codexHome":"'"$HOME"'"}}'
read -r initialized
echo '{"method":"remoteControl/status/changed","params":{"status":"disabled"}}'
read -r login
echo '{"id":2,"result":{"type":"chatgpt","loginId":"a","authUrl":"https://auth.openai.com/oauth/authorize"}}'
echo '{"method":"account/login/completed","params":{"loginId":"a","success":true}}'
id=2
reply() {
  id=$((id+1))
  read -r request
  case "$request" in *"$1"*) ;; *) exit 1;; esac
  echo '{"id":'"$id"',"result":'"$2"'}'
}
for n in 0 1 2; do
  reply account/read '{"account":{"type":"chatgpt","planType":"pro"},"userId":"fixture"}'
  reply account/rateLimits/read '{"accountId":"team","ordinaryUsageAllowed":true,"rateLimits":{"planType":"pro","primary":{"usedPercent":10},"spendControlReached":false}}'
  reply model/list '{"data":[{"model":"example","hidden":false}]}'
  if [ "$n" = 0 ]; then continue; fi
  reply thread/start '{"cwd":"'"$HOME"'","instructionSources":[],"thread":{"id":"t'"$n"'","cliVersion":"0.191.0-beta.1","cwd":"'"$HOME"'","ephemeral":true,"modelProvider":"openai"},"model":"example","modelProvider":"openai","sandbox":{"type":"readOnly","networkAccess":false},"approvalPolicy":"never"}'
  reply turn/start '{"turn":{"id":"a'"$n"'"}}'
  # before answer
  echo '{"method":"item/agentMessage/delta","params":{"threadId":"t'"$n"'","turnId":"a'"$n"'","delta":"answer"}}'
  echo '{"method":"turn/completed","params":{"threadId":"t'"$n"'","turn":{"id":"a'"$n"'","status":"completed"}}}'
done
"#;

const GROK: &str = r#"
reply() {
  read -r request
  case "$request" in *"$1"*) ;; *) exit 1;; esac
  echo '{"jsonrpc":"2.0","id":'"$2"',"result":'"$3"'}'
}
info='{"methodId":"grok.com","principalId":"fixture","teamBlockedReasons":[]}'
credits='{"on_demand_enabled":false,"subscription_tier":"SuperGrok","config":{"creditUsagePercent":10}}'
opts='{"sessionId":"s","configOptions":[{"type":"select","id":"model","category":"model","currentValue":"example","options":[{"value":"example"}]}]}'
test "$GROK_AGENT" = "$HOME/reviewable.md"
test "$GROK_TURN_SUMMARY" = false
grep -q 'id: GrokBuild:ask_user_question' reviewable.md
grep -q 'disallowedTools: .*GrokBuild:ask_user_question' reviewable.md
reply initialize 1 '{"protocolVersion":1,"agentCapabilities":{},"authMethods":[{"id":"grok.com"}]}'
read -r authenticate
reply get_url 3 '{"auth_url":"https://auth.x.ai/authorize","mode":"loopback"}'
echo '{"jsonrpc":"2.0","id":2,"result":{}}'
reply auth/info 100 "$info"
reply billing 101 "$credits"
for n in 0 1 2; do
  reply auth/info 110 "$info"
  reply billing 111 "$credits"
  reply session/new 2 "$opts"
  if [ "$n" = 0 ]; then continue; fi
  reply session/set_config_option 3 "$opts"
  reply auth/info 110 "$info"
  reply billing 111 "$credits"
  read -r request
  case "$request" in *"session/prompt"*) ;; *) exit 1;; esac
  echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"answer"}}}}'
  echo '{"jsonrpc":"2.0","method":"_x.ai/session_notification","params":{"sessionId":"s","update":{"sessionUpdate":"response_completed"}}}'
  echo '{"jsonrpc":"2.0","id":4,"result":{"stopReason":"end_turn"}}'
  echo '{"jsonrpc":"2.0","method":"_x.ai/session_notification","params":{"sessionId":"s","update":{"sessionUpdate":"turn_completed"}}}'
done
"#;

#[test]
fn grok_background_notices_survive_revalidation_and_a_second_session() {
    let script = GROK
        .replace(
            r#"  echo '{"jsonrpc":"2.0","id":'"$2"#,
            r#"  echo '{"jsonrpc":"2.0","method":"_x.ai/models/update","params":{"currentModelId":"example","availableModels":[]}}'
  echo '{"jsonrpc":"2.0","id":'"$2"#,
        )
        .replace("https://auth.x.ai/authorize", "https://auth.x.ai/oauth2/authorize")
        .replace(
            "for n in 0 1 2; do\n",
            r#"for n in 0 1 2; do
  opts=$(echo "$opts" | sed 's/"sessionId":"s[0-9]*"/"sessionId":"s'"$n"'"/')
"#,
        )
        .replace(
            r#"  reply session/new 2 "$opts"
"#,
            r#"  if [ "$n" != 0 ]; then
    read -r request
    case "$request" in *"session/new"*) ;; *) exit 1;; esac
    echo '{"jsonrpc":"2.0","method":"_x.ai/mcp_initialized","params":{"sessionId":"s'$((n-1))'","mcpToolCount":0,"elapsedMs":0}}'
    echo '{"jsonrpc":"2.0","id":2,"result":'"$opts"'}'
  else
    reply session/new 2 "$opts"
  fi
  echo '{"jsonrpc":"2.0","method":"_x.ai/session/setup","params":{"method":"session/new","phase":"response_ready","sessionId":"s'"$n"'"}}'
  if [ "$n" != 0 ]; then
    echo '{"jsonrpc":"2.0","method":"_x.ai/session_notification","params":{"sessionId":"s0","update":{"sessionUpdate":"last_turn_summary","summary":"done"}}}'
  fi
"#,
        )
        .replace(
            r#"  echo '{"jsonrpc":"2.0","id":4,"#,
            r#"  echo '{"jsonrpc":"2.0","method":"_x.ai/session_notification","params":{"sessionId":"s'$((n-1))'","update":{"sessionUpdate":"session_summary_generated"}}}'
  echo '{"jsonrpc":"2.0","method":"_x.ai/session_notification","params":{"sessionId":"s0","update":{"sessionUpdate":"last_turn_summary","summary":"done"}}}'
  echo '{"jsonrpc":"2.0","id":4,"#,
        )
        .replace(r#""sessionId":"s","update""#, r#""sessionId":"s'"$n"'","update""#);
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let connection = connect(CliProvider::GrokBuild, &script, &dir, &Checkout::default());
    let cancel = AtomicBool::new(false);
    for prompt in ["first", "second"] {
        let reply = connection.answer("example", prompt, &cancel, |_| {});
        assert_eq!(reply.as_deref(), Ok("answer"));
    }
}

#[test]
fn grok_revalidation_rejects_denied_access_tools_and_endless_notices() {
    for (event, count, error) in [
        (
            r#"{"jsonrpc":"2.0","method":"_x.ai/settings/update","params":{"allow_access":false}}"#,
            1,
            "Grok Build subscription access could not be verified.",
        ),
        (
            r#"{"jsonrpc":"2.0","method":"_x.ai/mcp/servers_updated","params":{"mcpServers":[{"name":"x"}]}}"#,
            1,
            "Grok Build tools are disabled.",
        ),
        (
            r#"{"jsonrpc":"2.0","method":"_x.ai/models/update","params":{"availableModels":[]}}"#,
            65,
            "Unexpected Grok Build response. Check the installed version.",
        ),
    ] {
        let notices = format!("  echo '{event}'\n").repeat(count);
        let script = GROK.replace(
            "  reply auth/info 110 \"$info\"\n  reply billing 111 \"$credits\"\n  reply session/new",
            &format!(
                "  if [ \"$n\" = 1 ]; then\n{notices}  fi\n  reply auth/info 110 \"$info\"\n  reply billing 111 \"$credits\"\n  reply session/new"
            ),
        );
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let connection = connect(CliProvider::GrokBuild, &script, &dir, &Checkout::default());
        let reply = connection.answer("example", "first", &AtomicBool::new(false), |_| {});
        assert_eq!(reply, Err(error.to_owned()), "{event}");
    }
}

#[test]
fn reuses_only_the_authenticated_process_and_streams_both_turns() {
    for (provider, script) in [(CliProvider::Codex, CODEX), (CliProvider::GrokBuild, GROK)] {
        let cancel = AtomicBool::new(false);
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let checkout = Checkout::default();
        let connection = connect(provider, script, &dir, &checkout);
        for name in ["first", "second"] {
            let other = dir.path().join(name);
            fs::create_dir(&other).unwrap();
            checkout.update(Some(&other));
            assert!(connection.needs_check());
            connection.check_checkout();
            assert!(!connection.closed());
        }
        checkout.update(None);
        assert_eq!(connection.capabilities().models, ["example"]);
        assert!(
            connection
                .answer("missing", "secret", &cancel, |_| {})
                .is_err()
        );
        for prompt in ["first", "second"] {
            let mut streamed = String::new();
            let reply = connection
                .answer("example", prompt, &cancel, |chunk| streamed.push_str(chunk))
                .expect("turn");
            assert_eq!(reply, "answer");
            assert_eq!(streamed, reply);
        }
        // The fixture exits after two turns. A third request must retire
        // the session instead of retrying it through any other route.
        assert!(
            connection
                .answer("example", "third", &cancel, |_| {})
                .is_err()
        );
        let until = std::time::Instant::now() + Duration::from_secs(3);
        while !connection.closed() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(connection.closed());
    }
}

#[test]
fn opening_the_installation_directory_retires_even_a_cloned_session() {
    for (provider, script) in [(CliProvider::Codex, CODEX), (CliProvider::GrokBuild, GROK)] {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let checkout = Checkout::default();
        let connection = connect(provider, script, &dir, &checkout);
        let pending = connection.clone();
        checkout.update(Some(dir.path()));
        let cancel = AtomicBool::new(false);
        assert!(
            pending
                .answer("example", "private", &cancel, |_| panic!("sent a turn"))
                .is_err()
        );
        assert!(connection.closed());
        checkout.update(None);
        assert!(connection.refresh(&cancel).is_err());
    }
}

fn fixture(provider: CliProvider, script: &str) -> Connection {
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .expect("fixture");
    connect(provider, script, &dir, &Checkout::default())
}

fn connect(
    provider: CliProvider,
    script: &str,
    dir: &tempfile::TempDir,
    repo: &Checkout,
) -> Connection {
    let cli = dir.path().join("cli");
    fs::write(
        &cli,
        format!("#!/bin/sh\nPATH=$PATH:/run/current-system/sw/bin\nset -eu\n{script}"),
    )
    .expect("write script");
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).expect("permissions");
    let cancel = AtomicBool::new(false);
    let mut installation =
        crate::installation::Installation::inspect(provider, cli, repo).expect("inspect");
    assert!(!installation.approved(), "fixture must require approval");
    installation.approve();
    let status = crate::installation::probe(&installation, repo, &cancel).expect("protocol");
    if provider == CliProvider::Codex {
        assert_eq!(
            status, "Codex App Server 0.191.0-beta.1 responded.",
            "expected fixture handshake"
        );
    }
    let process = installation.launch(repo, &cancel).expect("launch");
    Connection::start(process, &cancel, None, |_| Ok(())).expect("sign in")
}

#[test]
fn turn_start_rejection_preserves_connection_for_manual_retry() {
    let script = CODEX.replace(
        "  reply turn/start",
        r#"  if [ "$n" = 1 ]; then
    read -r request
    id=$((id+1))
    echo '{"id":'"$id"',"error":{"code":-32001,"message":"secret"}}'
    continue
  fi
  reply turn/start"#,
    );
    for code in [-32001, -32602] {
        let script = script.replace("-32001", &code.to_string());
        let connection = fixture(CliProvider::Codex, &script);
        let cancel = AtomicBool::new(false);
        let error = connection
            .answer("example", "question", &cancel, |_| {
                panic!("unexpected output")
            })
            .unwrap_err();
        assert_eq!(
            error,
            format!("Codex turn/start RPC error {code}. Try again.")
        );
        assert_eq!(
            connection
                .answer("example", "retry", &cancel, |_| {})
                .unwrap(),
            "answer"
        );
    }
}

#[test]
fn turn_start_unknown_rpc_code_closes_without_echoing_error_data() {
    let script = CODEX.replace(
        "  reply turn/start",
        r#"  read -r request
  id=$((id+1))
  echo '{"id":'"$id"',"error":{"code":-32099,"message":"private","data":{"token":"private"}}}'
  exit 0
  reply turn/start"#,
    );
    let connection = fixture(CliProvider::Codex, &script);
    let cancel = AtomicBool::new(false);
    let error = connection
        .answer("example", "question", &cancel, |_| {
            panic!("unexpected output")
        })
        .unwrap_err();
    assert_eq!(
        error,
        "Codex turn/start RPC error -32099. Reconnect in AI models."
    );
    let until = std::time::Instant::now() + Duration::from_secs(3);
    while !connection.closed() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(connection.closed());
}

#[test]
fn late_usage_only_belongs_to_the_completed_turn() {
    for turn in ["a1", "other"] {
        let script = CODEX.replace(
            "\ndone",
            &format!(
                r#"
  echo '{{"method":"thread/tokenUsage/updated","params":{{"threadId":"t1","turnId":"{turn}"}}}}'
done"#
            ),
        );
        let connection = fixture(CliProvider::Codex, &script);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            connection
                .answer("example", "first", &cancel, |_| {})
                .unwrap(),
            "answer"
        );
        let next = connection.answer("example", "second", &cancel, |_| {});
        if turn == "a1" {
            assert_eq!(next.unwrap(), "answer");
        } else {
            assert!(next.is_err());
        }
    }
}

#[test]
fn unconfirmed_start_requires_a_fresh_session() {
    let script = CODEX.replace(
        "  reply turn/start",
        r#"  echo '{"method":"model/verification","params":{"threadId":"t1"}}'
  reply turn/start"#,
    );
    let connection = fixture(CliProvider::Codex, &script);
    let cancel = AtomicBool::new(false);
    let error = connection
        .answer("example", "first", &cancel, |_| {
            panic!("unconfirmed output")
        })
        .unwrap_err();
    assert_eq!(error, "Codex turn/start received an unknown notification.");
    assert!(
        connection
            .answer("example", "second", &cancel, |_| {})
            .is_err()
    );
    let fresh = fixture(CliProvider::Codex, CODEX);
    assert_eq!(
        fresh
            .answer("example", "new request", &cancel, |_| {})
            .unwrap(),
        "answer"
    );
}

#[test]
fn late_mcp_startup_is_scoped_to_the_completed_thread() {
    for thread in ["t1", "other"] {
        let script = CODEX.replace("\ndone", &format!(r#"
  echo '{{"method":"mcpServer/startupStatus/updated","params":{{"threadId":"{thread}","name":"fixture","status":"failed","error":"private","failureReason":"reauthenticationRequired"}}}}'
done"#));
        let connection = fixture(CliProvider::Codex, &script);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            connection
                .answer("example", "first", &cancel, |_| {})
                .unwrap(),
            "answer"
        );
        let next = connection.answer("example", "second", &cancel, |_| {});
        if thread == "t1" {
            assert_eq!(next.unwrap(), "answer");
        } else {
            assert!(next.is_err());
        }
    }
}

#[test]
fn a_new_turn_tolerates_previous_mcp_progress_but_rejects_previous_text() {
    for (previous, allowed) in [
        (
            r#"{"method":"mcpServer/startupStatus/updated","params":{"threadId":"t1","name":"fixture","status":"ready"}}"#,
            true,
        ),
        (
            r#"{"method":"item/agentMessage/delta","params":{"threadId":"t1","turnId":"a1","delta":"stale"}}"#,
            false,
        ),
    ] {
        let script = CODEX.replace(
            "# before answer",
            &format!(r#"if [ "$n" = 2 ]; then echo '{previous}'; fi"#),
        );
        let connection = fixture(CliProvider::Codex, &script);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            connection
                .answer("example", "first", &cancel, |_| {})
                .unwrap(),
            "answer"
        );
        let mut text = String::new();
        let next = connection.answer("example", "second", &cancel, |part| text.push_str(part));
        if allowed {
            assert_eq!(next.unwrap(), "answer");
            assert_eq!(text, "answer");
        } else {
            assert!(next.is_err());
            assert_eq!(text, "");
        }
    }
}

#[test]
fn refresh_recovers_newly_advertised_models_and_rejects_an_account_switch() {
    let cancel = AtomicBool::new(false);
    let script = CODEX.replace(
        "  reply model/list",
        r#"  if [ "$n" = 1 ]; then
    reply model/list '{"data":[{"model":"gpt-6.3-astra","hidden":false,"defaultReasoningEffort":"high","supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high"}]}]}'
    continue
  fi
  reply model/list"#,
    );
    let connection = fixture(CliProvider::Codex, &script);
    assert_eq!(connection.capabilities().models, ["example"]);
    let fresh = connection.refresh(&cancel).unwrap();
    assert_eq!(fresh.capabilities().models, ["gpt-6.3-astra"]);
    assert_eq!(fresh.efforts("gpt-6.3-astra"), ["low", "high"]);
    assert_eq!(
        fresh
            .reasoning_efforts("gpt-6.3-astra")
            .unwrap()
            .default
            .as_deref(),
        Some("high")
    );

    let other = script
        .replace(
            "  reply account/read",
            r#"  if [ "$n" = 1 ]; then
    reply account/read '{"account":{"type":"chatgpt","planType":"pro"},"userId":"changed"}'
  else
    reply account/read"#,
        )
        .replace(
            "  reply account/rateLimits/read",
            "  fi\n  reply account/rateLimits/read",
        );
    assert!(
        fixture(CliProvider::Codex, &other)
            .refresh(&cancel)
            .is_err()
    );
}

#[test]
fn trace_explains_a_rejected_stream_and_session_loss_without_content() {
    // Isolate the process-wide sink from concurrently running connection fixtures.
    const CHILD: &str = "REVIEWABLE_TEST_CODEX_DISPATCH";
    static LINES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "connection::tests::trace_explains_a_rejected_stream_and_session_loss_without_content"])
            .env(CHILD, "1")
            .env_remove("REVIEWABLE_CODEX_TRACE")
            .status().unwrap();
        assert!(result.success());
        return;
    }
    assert!(crate::codex::set_trace_sink(|line| LINES
        .lock()
        .unwrap()
        .push(line)));
    let script = CODEX.replace("# before answer", r#"echo '{"method":"item/agentMessage/delta","params":{"threadId":"PRIVATE-thread","turnId":"a1","delta":"PRIVATE-answer"}}'"#);
    let connection = fixture(CliProvider::Codex, &script);
    let error = connection
        .answer("example", "PRIVATE-prompt", &AtomicBool::new(false), |_| {
            panic!("foreign output")
        })
        .unwrap_err();
    assert_eq!(error, "Unexpected Codex protocol response.");
    let log = LINES.lock().unwrap().join("\n");
    assert!(log.contains("session authenticated"));
    assert!(log.contains("invalid stream_thread_mismatch"));
    assert!(
        log.lines()
            .any(|line| line.contains("item/agentMessage/delta")
                && line.contains("thread_match=Some(false)")
                && line.ends_with("reject"))
    );
    assert!(log.ends_with("session closing turn_failed"));
    for secret in ["PRIVATE", "auth.openai.com", "fixture", "example"] {
        assert!(!log.contains(secret));
    }

    LINES.lock().unwrap().clear();
    let missing = CODEX.replace(r#""thread":{"id""#, r#""thread":{"unused""#);
    let connection = fixture(CliProvider::Codex, &missing);
    assert_eq!(
        connection
            .answer("example", "PRIVATE", &AtomicBool::new(false), |_| {})
            .unwrap_err(),
        "Unexpected Codex protocol response."
    );
    let log = LINES.lock().unwrap().join("\n");
    assert!(log.contains("invalid thread_id"));
    assert!(!log.contains("out request turn/start"));
}
