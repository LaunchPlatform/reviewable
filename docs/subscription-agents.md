# Ask AI with a coding subscription

**Proposal.** Let reviewers choose Codex or Grok Build alongside the direct
models in [the Ask AI implementation](https://github.com/LaunchPlatform/reviewable/pull/231).
Start with Codex. Each reviewer runs an official CLI locally and signs in with
their own account. Reviewable needs no hosted service or shared vendor key.

The first use case is a question about a diff such as “Does the caller handle
this new error?” The reviewer should be able to see which revision the agent
searched, follow a citation to the caller, and stop the search at any time.
A subscription may cover eligible agent usage. It does not grant general API
access or guarantee access to every model in the consumer app.

## Implementation status

The `reviewable-ai` crate defines the worker interface shared by simulation,
direct providers and subscription sessions. A subscription attempt checks
the active provider, account, billing mode and model before passing the
confirmed prompt to the session. Offline tests use a fake session.
The app still offers only simulation and direct providers. Saved model IDs
and the on-disk registry format are unchanged. The Unix transport runs a caller-verified
binary in a new private directory with a fresh home and fixed arguments.
It rejects repository-local paths, denies all client requests, and bounds
each frame to 1 MiB and each attempt to 8 MiB and 120 seconds. The worker
kills its process group on teardown. Other platforms fail closed.

The worker is for trusted executables only. A process group cannot contain
detached descendants or prevent internal CLI tools, host file access,
system-wide routing overrides or network calls. Vendor-specific policy
verification and account integration are still required before activation.

The Codex adapter targets the App Server v2 schema generated locally with
`codex-cli 0.172.0-alpha.2`. Tests cover browser login correlation, ChatGPT
identity and quota, paged model discovery, ephemeral threads, text streaming
and interruption. **Check installation** searches standard locations including the NixOS
system profile and up to 128 directory entries including absolute PATH entries.
This step never executes a binary. PATH-only matches are informational.
With an open checkout, a separate explicit action runs a system installation
in a temporary home. Codex must report the supported version and matching
home before Reviewable offers a temporary browser account check. Storybook exercises the picker with synthetic accounts.
Real processes report unverified billing until release testing establishes
routing, tool confinement and fallback behavior. No account is persisted.

The Grok Build adapter uses ACP v1 with flat model configuration options.
The app can check local installation and Storybook shows model selection.
ACP alone cannot attest to the account, subscription or API fallback settings.
The account check negotiates ACP, requests interactive grok.com authentication,
opens a loopback login on auth.x.ai and reads the auth method and reported
credit usage. Missing or enabled on-demand billing fails the check. A successful
check does not prove model eligibility or prevent future metered fallback.
The prompt path stops after initialization until a separate verifier is available.
Tests inject eligibility evidence only through a private fake transport.

## Connecting an account

1. In **AI models**, choose **Connect ChatGPT via Codex** or **Connect Grok
   Build**. Check the installed executable and version. If missing, link to
   the vendor's installation guide. Never install or update it silently.
2. Offer the CLI's browser sign-in or reuse its signed-in session. Show the
   active account, authentication method and available quota where reported.
   Let the CLI own credentials and refresh. Never import token files.
3. List models exposed by that session. Save a named choice and optionally
   make it the default. Keep multiple choices per account. Revalidate the
   account, provider and model before sending or resuming a conversation.
4. Preview the question, selected code, destination and permitted context.
   Explain that the CLI runs locally and can send source to its cloud service.
   Require explicit confirmation. Show activity and a Stop action during a turn.

If sign-in expires, the account changes, a model disappears or access runs
out, preserve the draft and explain how to reconnect or choose another model.
Never silently switch accounts, use API credits or retry with another provider.
If the billing mode cannot be established, disable the subscription option.
Removing a saved choice leaves the user's CLI login intact.

## Integration boundary

```mermaid
flowchart TD
    Picker["Ask AI model picker"] --> Direct["Direct provider request"]
    Picker --> Session["Agent session worker"]
    Session --> Codex["Codex App Server"]
    Session --> ACP["Agent Client Protocol"]
    ACP --> Grok["Grok Build"]
    Codex --> OpenAI["OpenAI account"]
    Grok --> xAI["Grok account"]
    Session --> Scope["Approved context and tool policy"]
    Scope --> Snapshot["Reviewed revision"]
```

Keep the direct request path and offline simulation available. Share saved
model identities, the picker, prompt preview, progress and history. Agent
sessions additionally need capability negotiation, account checks, tool
decisions, cancellation and session teardown. Keep protocol details out of
egui. The `reviewable-ai` crate owns direct provider protocols, destination
validation, keyring access, model discovery and OpenRouter authorization.
The app owns the registry, session secrets, worker lifecycle and UI.

| Adapter | Proposed transport and verification |
| --- | --- |
| Codex | Launch `codex app-server` over stdio. Initialize JSON-RPC, use `account/read`, `account/login/start`, `account/rateLimits/read` and `model/list` where supported. Start a thread with `thread/start`, send `turn/start`, consume streamed events and stop with `turn/interrupt`. Generate bindings against a tested CLI version. |
| Grok Build | Launch `grok agent --no-leader stdio`. Use the CLI's browser login and negotiate [ACP](https://agentclientprotocol.com/) capabilities. Test `session/new`, model options, `session/prompt`, updates, permission requests and `session/cancel`. Verify how the CLI reports account and billing mode independently of ACP. Evaluate the Rust `agent-client-protocol` crate against recorded synthetic sessions. |

Use Tokio process and I/O support with Serde JSON in a background worker.
Accept only trusted executable paths outside the repository. Start in an
isolated directory with an allowlisted environment. Exclude API keys and
endpoint overrides. Check for persisted CLI overrides and fail closed on
unexpected routing. Bound message sizes, queued output, turn duration and
tool rounds. On cancellation, ignore late events, interrupt the turn and
reap the process tree if it fails to exit. Keep raw protocol messages,
credentials and tool output out of logs and persisted history.

## When the agent needs more code

Start with the confirmed selection. Offer additional read-only context only
when the runtime can enforce the scope. A read-only filesystem can still
expose private files. Tool activity notifications alone cannot prevent access.

- Bind each session to one repository, revision, diff side, account and model.
  Materialize an isolated snapshot from the displayed revision. For worktree
  reviews freeze the reviewed content. If a matching snapshot is unavailable,
  keep the selection and explain why exploration is unavailable.
- Permit file reads, directory listing, text and symbol searches, references
  and related diffs within that snapshot. Exclude ignored files, credentials,
  binaries, Git metadata and links escaping the snapshot. Bound bytes and
  results. Validate citations against the snapshot before opening them.
- Deny writes, arbitrary shell commands, hooks, external tools, web search and
  network access beyond required vendor services. Treat repository instructions
  as untrusted input. Verify isolation separately for each runtime and OS,
  including tools the CLI runs internally. Never use blanket approval flags.
- Preview additional code before disclosure. A single agent turn can make
  multiple remote calls. If exact request confirmation cannot be enforced,
  keep that mode disabled pending an explicit product and policy decision.
  Repository trust for local analysis does not authorize cloud disclosure.
- Show requested files and decisions as the turn runs. Cancel on scope changes.
  Preserve the original response on retry and ask for fresh confirmation.

## Following a citation

A direct Ask AI answer can cite the selected lines of a local commit diff
with a relative Markdown link such as `[caller](src/main.rs#L42)`. Use the
repository-relative path on the side sent, including the original name for
a rename. The reviewer can supply this format in the question. Reviewable
does not add a path or revision to the outgoing prompt.

On click, Reviewable checks the saved model, repository, file, and pinned
comparison before navigating through the existing annotation history. Only
lines in the requested range or chosen whole-file side are eligible. The
model cannot choose a revision or supply a Reviewable URL. Worktree and
remote PR answers, other files and reloaded history have no citation grants.

## Delivery and acceptance tests

| PR | Deliverable | Evidence before enabling |
| --- | --- | --- |
| A | Shared model and agent interfaces | Existing saved models, offline chat and direct requests survive migration. |
| B | Subprocess worker and permission handling | Fake CLIs cover malformed frames, oversized replies, crashes, timeouts, denied tools, cancellation and stale events. |
| C | Codex account and model picker | Test sign-in, account switching, rate limits, streaming and interruption. Reject API-key sessions and unsupported versions. |
| D | ACP adapter and Grok Build preset | Test missing capabilities, expired login, ineligible tiers and API-key fallback. Verify permission handling against a supported release. |
| E | Repository exploration and citations | Test deleted lines, mismatched checkouts, ignored files, symlink escapes and malicious project instructions. Follow a citation to the correct historical caller. |

Keep CI offline with synthetic repositories and protocol fixtures. Before
enabling each integration, run an explicitly authorized smoke test with a
real eligible account and synthetic code. Record the OS, CLI version, model,
quota behavior and permission results without account identifiers or secrets.

## Evidence and release decisions

- [Codex](https://github.com/openai/codex#using-codex-with-your-chatgpt-plan)
  documents ChatGPT sign-in including Pro. Check [plan limits](https://help.openai.com/en/articles/11369540-codex-in-chatgpt)
  and the [App Server protocol](https://github.com/openai/codex/tree/main/codex-rs/app-server)
  against the supported release.
- [Grok Build](https://github.com/xai-org/grok-build) documents
  [browser authentication and API-key fallback](https://github.com/xai-org/grok-build/blob/main/crates/codegen/xai-grok-pager/docs/user-guide/02-authentication.md)
  and [embedding via ACP](https://github.com/xai-org/grok-build/blob/main/crates/codegen/xai-grok-pager/docs/user-guide/15-agent-mode.md).
  Its [subscription check](https://github.com/xai-org/grok-build/blob/main/crates/codegen/xai-grok-shell/src/agent/subscription_check.rs)
  leaves actual eligibility to server policy. Confirm eligible plans and
  whether an embedded session can incur extra charges.
- Both projects publish first-party source under Apache 2.0. Use separately
  installed CLIs initially. Review license and notice obligations for any
  shipped bindings or dependencies. Separately verify current vendor terms
  for third-party desktop integration, subscription usage, data retention
  and commercial distribution before release. Live account access and
  service permissions remain unverified.
