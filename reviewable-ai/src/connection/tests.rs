//! Exercise real pipes, login, discovery, revalidation and two independent
//! prompts in the same process. No credentials or network are involved.
use super::*;
use std::{fs, os::unix::fs::PermissionsExt};
const CODEX: &str = r#"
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
  reply thread/start '{"cwd":"'"$HOME"'","instructionSources":[],"thread":{"id":"t","cliVersion":"0.191.0-beta.1","cwd":"'"$HOME"'","ephemeral":true,"modelProvider":"openai"},"model":"example","modelProvider":"openai","sandbox":{"type":"readOnly","networkAccess":false},"approvalPolicy":"never"}'
  reply turn/start '{"turn":{"id":"a"}}'
  echo '{"method":"item/agentMessage/delta","params":{"threadId":"t","turnId":"a","delta":"answer"}}'
  echo '{"method":"turn/completed","params":{"threadId":"t","turn":{"id":"a","status":"completed"}}}'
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
fn reuses_only_the_authenticated_process_and_streams_both_turns() {
    for (agent, script) in [(Agent::Codex, CODEX), (Agent::GrokBuild, GROK)] {
        let dir = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .expect("fixture");
        let repo = dir.path().join("repo");
        fs::create_dir(&repo).expect("checkout");
        let cli = dir.path().join("cli");
        fs::write(
            &cli,
            format!("#!/bin/sh\nPATH=$PATH:/run/current-system/sw/bin\nset -eu\n{script}"),
        )
        .expect("write script");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).expect("permissions");
        let cancel = AtomicBool::new(false);
        let mut installation =
            crate::installation::Installation::inspect(agent, cli, &repo).expect("inspect");
        assert!(!installation.approved());
        installation.approve();
        let status = crate::installation::probe(&installation, &repo, &cancel).expect("protocol");
        if agent == Agent::Codex {
            assert_eq!(status, "Codex App Server 0.191.0-beta.1 responded.");
        }
        let process = installation.launch(&repo, &cancel).expect("launch");
        let connection = Connection::start(process, &cancel, |_| Ok(())).expect("sign in");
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
