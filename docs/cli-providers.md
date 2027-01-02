# Ask AI with a CLI provider

## Using the experimental connection

1. Install the official CLI on Unix or Windows. With or without a repository open, go to
   **Project → AI models… → Add model** and select **Codex CLI** or **Grok Build**. **Find codex** or **Find grok**
   checks your saved choice first, then searches absolute `PATH` entries
   in order, skipping unsafe candidates. Desktop fallback directories
   include user and system bins, Homebrew on macOS and Nix profiles on Linux
   (including `~/.nix-profile/bin` and `/run/current-system/sw/bin`).
   **Custom path… → Check path** overrides discovery for the current choice.
   Enter an absolute file path without arguments. Discovery never runs a CLI.
   On Windows, choose a local `codex.exe` or `grok.exe`. If your package manager
   provides a `.cmd` or PowerShell wrapper, use **Custom path…** to select
   the native executable directly. Windows paths through junctions or other
   reparse points are rejected. WSL is unnecessary.
2. Verify the path and resolved executable. Approval lets the file run as
   you and handle sign-in and shared code. **Approve once** keeps
   the choice in memory. **Approve and remember** saves the provider, entry
   path, resolved path and file identity in local app data under `cli-approvals`.
   The approval file contains no credentials. A package upgrade or changed symlink target
   requires approval again. To return to PATH discovery, disconnect, choose
   **Forget saved CLI** and check again. A missing saved file stays visible
   as an error until you forget it or choose another file.
   Verification runs automatically after approval. Choose **Sign in with browser**.
   This creates a new CLI home. Reviewable neither imports a terminal login
   nor stores browser credentials in the model registry.

   For Codex, **Approve and remember** also saves your next successful login.
   On Windows, Reviewable encrypts it with user-scoped DPAPI and stores it in
   local app data. This avoids the Windows Credential Manager size limit.
   Programs running as the same Windows user can also decrypt the file.
   Existing Credential Manager logins migrate after account verification.
   Other platforms use the OS keyring. The approval file holds an opaque
   reference. If a previous attempt never saved your login, sign in once
   again. If saving fails, the connection lasts for this window only.
   **Approve once** and Grok sign-ins always last for this window only.

   At startup, Reviewable reads the local approval reference and
   restores selected models from the model registry to the model picker.
   The saved model catalog includes the reasoning effort levels and default
   Codex last reported for each model. If the registry lacks these details,
   the next successful connection fills them in.
   Your own effort choice lasts only for this window. The first
   **Send**, **Retry** or **Refresh models** checks the remembered executable
   and starts Codex in a fresh private home with the saved authentication.
   Reviewable checks the account, subscription quota and model list before
   sending anything from your review. Refresh never sends code. If the
   connection fails, try again when online. Your choices stay in the picker.
   If you need to sign in again after a failed refresh, choose **Connect**.
3. Use the arrows to move models between **Available** and **Selected**.
   **Edit** opens the last saved model list, even after restarting Reviewable.
   If signed out, choose **Connect**
   to load the full list and use the provider in this window.
   Use **Refresh models** to recheck the catalog without signing in again.
   Saved models missing from the catalog stay visible in settings until
   you remove them. After verification, the picker lists only selected models available to that account. Enter a custom display name or clear it to restore the short name. Choose **Save** for a new provider or **Update** when editing. These choices and tool permissions apply across projects. Returning to **All models** discards unsaved edits. Pick a model and an optional reasoning effort in the composer. Check your selection before
   clicking **Send** or **Retry**. Both immediately share your question
   and attached code, including all parts, with the provider.
   Each question uses a fresh thread or ACP session in the same signed-in
   process. Responses stream into chat. Tool-based annotations and the raw
   request editor require an API model.
4. Closing the window ends its process and preserves any saved login.
   **Remove** clears the saved models, names and permissions, ends this window’s connection and removes the saved Codex login.
   For Codex, wait for the local approval lookup to finish before removing it. Other running windows keep their own processes. If deletion fails, check access to your local app data or unlock
   your keyring and retry **Remove**. To hide a model and clear its display name while staying signed in, move it back to **Available** and choose **Update**. A Codex overload or invalid-parameters
   rejection before a turn starts keeps the model available for manual
   **Retry**. Each attempt rechecks the account, quota and model. The
   console reports numeric RPC codes and known notification names without
   copying CLI messages. Cancellation or an ambiguous failure can terminate
   the process. Retry reconnects a remembered Codex login. For window-only
   connections, sign in again. An unavailable
   CLI provider never redirects to another provider or uses a saved API key.

## Compatibility and limits

- Opening, switching or closing a repository keeps the signed-in process.
  Reviewable excludes Git worktrees from CLI paths and approval storage even
  before opening a project. It checks intermediate symlinks as well as the
  resolved path. If the open checkout contains the entry point, executable
  or private CLI home, Reviewable ends that connection. Choose a trusted
  installation outside the checkout to reconnect.

- Reviewable checks the file and checkout boundary again before protocol
  testing and sign-in. Mutable hard links are blocked. Read-only files in
  root-owned directory trees can be shared by package stores. The final
  identity check and process creation are separate operations. Trust the
  local account and installer, and avoid updating the CLI during launch.

- On macOS, Reviewable accepts Homebrew's default layout at `/opt/homebrew`
  for CLIs in `Caskroom`, `Cellar`, `bin`, `lib` and `opt`. Homebrew's own
  Git repository does not count as a checkout there, and directories above
  the one that holds the executable may be writable by the `admin` group.
  Your account must own the Homebrew installation, so a prefix owned by
  another user is rejected. Other administrators of the Mac can replace a
  CLI installed there. Replacing the approved executable requires approval
  again, but changes to helper files elsewhere in the package are not
  tracked. Group-writable executables, a group-writable directory holding
  the executable, world-writable directories and repositories nested inside
  Homebrew are still rejected.

- Codex uses App Server v2 without a release allowlist. **Test protocol**
  checks initialization and the isolated home. Sign-in then verifies the
  browser flow, account, subscription usage and available models. If the
  handshake identifies a CLI version, threads from that same process must
  report it consistently. A later connection can use a different release.
  Keep remote control disabled and ensure Linux permits Codex sandbox setup.
  The app checks ChatGPT login, plan, ordinary included usage, quota windows
  and model list. It rejects active credits or exceeded limits. Requests use
  ephemeral read-only threads with shell and web search disabled.
- Grok Build must support ACP v1, the `grok.com` browser flow, the xAI auth
  and billing extensions, and flat model options. The adapter accepts SuperGrok
  and Heavy tiers with available included usage and on-demand billing disabled.
  It disables the shared leader and pins a dedicated profile through both the CLI flag and GROK_AGENT. The profile disables automatic CLI tools. Reviewable handles model lookup requests outside the CLI process.
- Each exchange has a 120-second deadline, an 8 MiB traffic limit and a
  1 MiB frame limit. The worker rejects checkout-local binaries, clears the
  inherited environment and denies CLI requests to the client. A Unix process group
  or Windows job object cannot sandbox arbitrary executables or guarantee removal of detached children.
  Use only trusted installations outside the checkout.
- CLI and provider policy can change. Local checks cannot guarantee billing or
  tool behavior on a live account. Tests use synthetic subprocesses and simulated
  accounts. A live release check with consent is still outstanding. Start with
  a synthetic question in a disposable checkout. Check the destination and
  provider usage records before sharing private code.

## Integration boundary

```mermaid
flowchart TD
    Picker["Ask AI model picker"] --> API["API provider request"]
    Picker --> Session["CLI session worker"]
    Session --> Codex["Codex App Server"]
    Session --> ACP["Agent Client Protocol"]
    ACP --> Grok["Grok Build"]
    Codex --> OpenAI["OpenAI account"]
    Grok --> xAI["Grok account"]
    Session --> Scope["Approved context and tool policy"]
    Scope --> Snapshot["Selected revision"]
```

Keep the API request path and offline simulation available. Share saved
model identities, the picker, prompt preparation, progress and history. CLI
sessions additionally need capability negotiation, account checks, tool
decisions, cancellation and session teardown. Keep protocol details out of
egui. The `reviewable-ai` crate owns API provider protocols, destination
validation, credential access, model discovery and OpenRouter authorization.
The app owns the registry, session secrets, worker lifecycle and UI.

| Adapter | Proposed transport and verification |
| --- | --- |
| Codex | Launch `codex app-server` over stdio. Initialize JSON-RPC, use `account/read`, `account/login/start`, `account/rateLimits/read` and `model/list` where supported. Start a thread with `thread/start`, send `turn/start`, consume streamed events and stop with `turn/interrupt`. Generate bindings against a tested CLI version. |
| Grok Build | Launch `grok agent --no-leader --agent-profile reviewable.md stdio`. Use the CLI's browser login and negotiate [ACP](https://agentclientprotocol.com/) capabilities. Test `session/new`, model options, `session/prompt`, updates, permission requests and `session/cancel`. Verify how the CLI reports account and billing mode independently of ACP. Evaluate the Rust `agent-client-protocol` crate against recorded synthetic sessions. |

Use Tokio process and I/O support with Serde JSON in a background worker.
Accept only trusted executable paths outside the repository. Start in an
isolated directory with an allowlisted environment. Exclude API keys and
endpoint overrides. Check for persisted CLI overrides and fail closed on
unexpected routing. Bound message sizes, queued output, turn duration and
tool rounds. On cancellation, ignore late events, interrupt the turn and
reap the process tree if it fails to exit. Keep raw protocol messages,
credentials and tool output out of logs and persisted history.

## When the model needs more code

For current provider permissions, approval prompts and public HTTPS access,
see [Additional lookups](ask-ai.md#additional-lookups). The design notes
below describe the isolation of the CLI process itself.

Start with the confirmed selection. Offer additional read-only context only
when the runtime can enforce the scope. A read-only filesystem can still
expose private files. Tool activity notifications alone cannot prevent access.

- Bind each session to one repository, revision, source side, account and model.
  Materialize an isolated snapshot from the displayed revision. For worktree
  reviews freeze the selected content. If a matching snapshot is unavailable,
  keep the selection and explain why exploration is unavailable.
- Permit file reads, directory listing, text and symbol searches, references
  and related diffs within that snapshot. Exclude ignored files, credentials,
  binaries, Git metadata and links escaping the snapshot. Bound bytes and
  results. Validate citations against the snapshot before opening them.
- Deny writes, arbitrary shell commands, hooks, external tools, web search and
  network access beyond required vendor services. Treat repository instructions
  as untrusted input. Verify isolation separately for each runtime and OS,
  including tools the CLI runs internally. Never use blanket approval flags.
- Preview additional code before disclosure. A single chat turn can make
  multiple remote calls. If exact request confirmation cannot be enforced,
  keep that mode disabled pending an explicit product and policy decision.
  Repository trust for local analysis does not authorize cloud disclosure.
- Show requested files and decisions as the turn runs. Cancel on scope changes.
  Preserve the original response on retry and ask for fresh confirmation.

## Following a citation

An answer from an API provider can cite the selected lines of a local commit diff
with a relative Markdown link such as `[caller](src/main.rs#L42)`. Use the
repository-relative path on the side sent, including the Before path for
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
| A | Shared API and CLI provider interfaces | Round-trip model selections and verify that retries cannot switch providers. |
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
