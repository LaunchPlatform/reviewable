# Troubleshooting Reviewable

For frame timings, enable **Record UI metrics for this session** in **Settings → Diagnostics**. Use **Copy latest metrics** for a one-second summary. Uncheck the box to stop. This works independently of file logging. See [Profiling Reviewable’s UI](ui-profiling.md).

## Capture one run for sharing

Start Reviewable from the checkout with a new filename in your home folder.
The final dot opens the current checkout. Replace it with a different project
path or omit it to start without a project.

```sh
cargo run --bin reviewable -- --log-file "$HOME/reviewable.jsonl" .
```

For a built executable, use `reviewable --log-file "$HOME/reviewable.jsonl" .`.
Use the foreground executable, since the detached `revw` launcher accepts only
a project path. Choose a new file outside the repository and the rolling logs
folder. Reviewable refuses to overwrite existing files.

1. Reproduce the problem once. Note the last action and the approximate time.
2. Close the window and open `reviewable.jsonl` in a text editor. The last
   line should contain `"event":"capture_end"` and `"dropped":0`. A nonzero
   count, missing footer or `truncated` event means records may be missing.
   The writer uses a bounded queue and stops at 4 MiB. Try a shorter run with
   a new filename if necessary.
3. Review the contents before attaching the file to a troubleshooting chat.
   Reviewable never uploads it. Delete the file when done. **Clear logs**
   only clears the rolling logs.

The file contains one JSON object per line. It captures all application
diagnostic events through TRACE, independently of the normal log level.
Look at `component`, `event` and `unix_ms` to follow UI commands, repository
loads, Git operations, GitHub requests, settings, indexing, language servers
and background jobs. Group related events by `operation`. A command records
the requested action, not its outcome. Some actions bypass the command router.
Only instrumented events are recorded. Raw terminal and third-party output
are excluded.

The file includes the build, OS, timing, command names, process ID, request
status, review line numbers and sanitized validation details. It omits
command arguments, file paths, source, prompts, responses, credentials, PR
numbers, repository commit prefixes and GitHub request IDs. Even without
those values, a trace can reveal work times and usage patterns.

## Reproduce and collect

1. Open **Settings → Diagnostics**. Use **Copy diagnostic info** to capture the version, build revision, debug or release profile, platform, effective level, storage availability and dropped count. The copy contains no log entries or local path. A source archive without Git metadata may show `unknown`. Packagers can supply a full Git object ID through `REVIEWABLE_REVISION` at build time.
2. Choose **Enable debug until exit**, record the time and reproduce once. **Restore startup level** ends the override early. No preference file changes. For a developer launch use `RUST_LOG=reviewable=debug` or a single level such as `RUST_LOG=trace`. The supported levels are ERROR, WARN, INFO (default), DEBUG and TRACE. Other directives fall back to INFO. TRACE adds worker flow and uses the same privacy rules.
3. Choose **Open logs folder**. Read `reviewable-0.jsonl` first. Files 1 through 3 are progressively older. Each holds up to 1 MiB. Rotation depends on size, with no time expiry. **Clear logs…** requires confirmation and removes all four files across launches. Wait for confirmation that the logs were cleared. If the queue is busy or storage is unavailable, Settings reports failure and you can retry. New events can immediately start another file.
4. Locate the failure by time and component. Within a launch, group by `pid` and `operation`, then match `github.request` to its response and each `api_error`. IDs are process-local. Check the nearest `startup` record if a PID was reused. Timestamps are Unix milliseconds in UTC. `elapsed_ms` measures time since the enclosing job began and `github.request_ms` measures the individual request. A later independent refresh can have a new operation ID. Match the PR number and timing.
5. Review the selected lines locally before sharing. Even sanitized metadata can reveal work times, PR numbers, revision prefixes and GitHub request IDs. Share the minimum needed with the intended recipient. Avoid attaching the whole folder, settings, terminal output, screenshots of a private review, or raw HTTP traffic. There is no automatic upload.

| Platform | Log directory |
| --- | --- |
| Linux | `$XDG_STATE_HOME/reviewable/logs`, normally `~/.local/state/reviewable/logs` |
| macOS | `~/Library/Logs/Reviewable` |
| Windows | `%LOCALAPPDATA%\Amendable\reviewable\logs` |

With [jq](https://jqlang.org/) installed, run these commands from the log folder. Substitute the PID and operation number from the first command. Include older files as needed, oldest first. The second command exports a local file that you manage separately from log retention.

```sh
jq -c 'select(.level == "ERROR" or .event == "submitted") | [.unix_ms,.pid,.operation,.component,.event,.github.status]' reviewable-0.jsonl
jq -c 'select(.pid == 1234 and .operation == 17)' reviewable-0.jsonl > operation.jsonl
```

## Interpret failures

| Signal | Next check |
| --- | --- |
| REST 422, `validation` | Read every `api_error` with the same request number. Inspect resource, field, code and normalized message. |
| HTTP 200, `graphql_error` | Check `validation.error_type` and `validation.path`. `UNPROCESSABLE` indicates rejection even though the transport succeeded. |
| HTTP 200, `missing_mutation_result` | The mutation object was absent or null. Verify remote state before retrying. |
| `cancelled_after_response` | Cancellation raced a server response. Check GitHub before repeating a write, even if the status was 201. |
| `submitted` or `merged` followed by another failure | The write succeeded. Inspect the next request, including refresh or cleanup. Avoid duplicate publication. |
| `authorization`, `access_restricted`, `FORBIDDEN` | Check sign-in, installation scope, SSO and permissions. A 403 can also indicate throttling. Check `rate_limited` for HTTP 429. |
| `network` without HTTP status | Check connectivity and timeouts. An interrupted write can have an unknown outcome. |
| `invalid_response`, `http_error` | Check status and GitHub request ID, if available. A 404 can hide a private resource. |
| Local `failed`, `panic`, `unexpected_exit` | Inspect preceding events for the same job. Check Git availability, trust and installed language servers as appropriate. A gitoxide fallback warning can be followed by successful CLI completion. |
| `cancelled` or `stale` | Check whether newer work superseded the job. |

### PR #122 offline examples

These are abbreviated, synthetic projections of two error records. Both have the same HTTP status. In the first, the end line exceeds the original patch hunk. In the second, the range fits but a pending GitHub review blocks direct delivery.

```jsonl
{"event":"api_error","github":{"endpoint":"pulls.comments.create","pr":122,"status":422,"comment":{"delivery":"publish_now","start_line":12,"start_side":"RIGHT","line":19,"side":"RIGHT","inside_hunk":false,"pending_review":false},"validation":{"field":"line","message":"line outside diff hunk"}}}
{"event":"api_error","github":{"endpoint":"pulls.comments.create","pr":122,"status":422,"comment":{"delivery":"publish_now","start_line":12,"start_side":"RIGHT","line":14,"side":"RIGHT","inside_hunk":true,"pending_review":true},"validation":{"message":"pending review already exists"}}}
```

The review worker records the submitted side and line numbers after coordinate translation. A selection outside the original patch may be delivered as a linked file thread. Replies and conversation comments have no new range. The pending flag reflects the preflight check. A later 422 can indicate that a review started after that check. A `pending_review_conflict` event means preflight prevented the write. Offline tests exercise both 422 causes, successful submissions, null mutation results and refresh failures without posting to GitHub.

## Design and limits

Reviewable already depends indirectly on `tracing`. Spans and subscriber filters would support general instrumentation, but a global subscriber would need a restrictive custom layer to exclude dependency output and arbitrary formatting. `tracing-appender` provides a bounded nonblocking writer and time-based rolling files. A strict byte ceiling and coordinated clearing still need storage logic. The application instead uses a small typed event boundary, thread-local operation scopes, existing Serde and directories crates, and a 512-entry standard-library queue. No new dependencies or console are required.

Only static labels and selected metadata enter the writer. Server messages are mapped to known categories. Unknown strings become `redacted`. The classifier keeps up to 32 GraphQL path segments and reads at most 256 KiB for non-success response bodies. It omits arbitrary values and raw payloads. Never add formatted errors, request URLs, query text, headers, panic payloads or source snippets to event fields.

The writer handles serialization, directory creation, locking, rotation and clearing away from egui. A busy file lock, full queue or storage error can drop events. Check the dropped count, disk space and directory permissions. After the event loop closes, shutdown waits up to 250 ms for the writer. A slow filesystem or abrupt termination may lose the final events. Run `cargo test --locked --lib diagnostics` for offline checks.

## Follow-up

Consider a built-in operation export if manual extraction proves cumbersome.

For local PR performance traces and benchmark methodology, see [file-switch timings](file-switch.md).

## Codex App Server dispatch

The same `--log-file` capture includes Codex dispatch events when you use
Ask AI. For a missing model, check `codex` records with `event` set to
`models`. Their `detail` includes `signed_in`, `saved` and `active`, without
model names. For Codex, `active` counts registered models. With a remembered
sign-in, it can be positive while `signed_in` is false. **Send**, **Retry**
and **Refresh models** can open and verify the CLI connection.
While signed in, `login_saved` reports whether the live connection has saved
its current credentials. Before connecting, use the startup records below.

To investigate a missing selection, capture startup and open **AI models**
before signing in again. Note which provider is affected and its status.
If offered, try **Refresh models** once. This checks the connection without
sending review code. For Windows previews, see the [preview launcher](development.md#preview-a-trusted-github-branch-or-pull-request-on-windows).

Check the `codex` protocol records for these markers.

- `login approval_unavailable` means the local approval was missing or could
  not be read safely. `login no_reference` means it had no saved sign-in.
- `login reference_found` means a saved reference was found. It does not
  establish that the credential is still available. Compare `saved` (selected
  model count) with `active` before and after refreshing.
- After `login resume_started`, a failure marker can identify an executable
  check, a changed reference, a credential read or a launch failure.
  `login resume_failed` follows a failed connection check after launch.
- `login storage_read_failed`, `login storage_write_failed` and
  `login storage_update_failed` identify failures reading, saving or updating
  the login. Check access to local app data and your Windows profile for
  DPAPI, or the OS keyring on other platforms. Older builds used
  `keyring_` in place of `storage_` for these events.

For a slow reconnect, compare the `duration_ms` fields on the `startup` lines.
`approval` loads the saved reference, `inspect` checks the executable and
`credential_read` reads the saved login. The worker reports `prepare` for
isolated process setup, `verify` for the final executable and path checks,
and `spawn` for starting the process. Windows hashes the executable during
both `inspect` and `verify`. The worker emits these timings after the launch
attempt. Use the protocol timestamps from `initialize` to `session authenticated`
for the remaining connection time. See the [Windows verification benchmarks](windows-cli-performance.md)
for how to separate hashing time from file I/O.

A `skills/changed` notification invalidates a skill list that Reviewable
does not use. The client ignores it even during account checks and streaming.

For a failed turn, find the last `reject` or `transport` line
before `session closing`. For example, `invalid stream_thread_mismatch`
means a notification carried a different thread ID. An `account/read`
alone is a verification check. A browser login starts with `account/login/start`.

### Inspect dispatch in the terminal

For stderr only, use `REVIEWABLE_CODEX_TRACE=1 target/debug/reviewable`.
Only share lines beginning with `codex +`. Both forms of tracing are off by default.
Time is
relative to the first traced client in the process. Outbound lines mark attempted sends. Inbound
lines report the decision at dispatch. A response can pass dispatch and still
fail later checks on the account, billing, model or sandbox. A match of
`None` means no comparison was available. For an early turn announcement,
check the turn match on the following RPC response. An error code appears
only for numeric RPC errors. The trace never includes payloads or actual IDs.

The [method inventory](../reviewable-ai/src/codex/server-methods.txt) contains
the 88 server notifications followed by the 10 server requests from the
installed App Server schema. To refresh it, use `codex app-server generate-json-schema`
in an isolated home, then extract `.oneOf[].properties.method.enum[]` from
ServerNotification.json and ServerRequest.json in that order. This inventory
only controls which names may appear in diagnostics. Other names are redacted
as `unknown`. Responses have no method.

| Phase | Dispatch rules |
| --- | --- |
| All | Ignore disabled remote control and well-formed app lists. Stop on configuration warnings or enabled remote control. The worker denies server requests with RPC error `-32601` before dispatch. |
| MCP startup | Ignore validated `mcpServer/startupStatus/updated` for an announced or active thread, or the last completed thread. This applies across RPC boundaries. Reject missing or unrelated thread IDs. |
| Login | Require successful completion for the pending login. Allow account and quota updates while awaiting completion and during the first subsequent account read. |
| Discovery and thread creation | Require the matching RPC response. Allow status announcements. Require thread starts to match the pending creation and its destination metadata. Account and quota changes block disclosure outside the initial login exception. |
| Awaiting turn response | Match thread start and status by thread. Check both known advisory warnings. Correlate a single early turn start with the response. Never infer permission to retry from a notification. |
| Streaming | Check the active thread and turn for text, reasoning, token usage and completion. Allow only user, assistant and reasoning items. Ignore quota updates during the turn and recheck before the next prompt. |
| After completion | Ignore trailing token usage only for the last successful thread and turn pair. The next explicit request revalidates the account, quota and models. An ambiguous failure retires the connection. |

The [App Server schema](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/schema/json/v2/McpServerStatusUpdatedNotification.json)
requires a server name and startup state (`starting`, `ready`, `failed` or
`cancelled`). Reviewable requires the thread ID supplied by the thread event
sender. This notification has no turn ID. It cannot acknowledge a turn, grant
tool access or initiate authentication. Names and failure details stay private.

Unlisted events at each phase fail closed, including model reroutes, settings
changes, hooks, tool activity and unrecognized capability updates. The trace
does not initiate a turn or change retry behavior.
