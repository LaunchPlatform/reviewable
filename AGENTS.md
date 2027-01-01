# Agent notes

Reviewable is a desktop prototype. Product intent lives in [docs/design.md](docs/design.md). This tree contains the local review shell and optional GitHub connection.

Use [GLOSSARY.md](GLOSSARY.md) for names in code, UI, stories and documentation. Check existing definitions before introducing a concept. Add new terms there and use them consistently across all surfaces.

For local logs, privacy rules and offline GitHub failure triage, see [docs/diagnostics.md](docs/diagnostics.md).

- Edition 2024. The compiler pin is `rust-toolchain.toml` (1.99.1), with clippy and rustfmt.
- `rustfmt.toml` sets `style_edition`, `edition`, and `newline_style`. Stable rustfmt 1.99.1 rejects `group_imports` and `imports_granularity` (nightly-only), so those keys are omitted.
- Rust quality configuration follows BeautifulRust: workspace lints live in `[workspace.lints]` in `Cargo.toml`, clippy thresholds live in `clippy.toml` (`max-fn-params-bools = 0`, test allowances), and agent skills live in `.agents/skills/` (`rust-best-practices`, `rust-review`, `rust-port`).
- Keep functions cohesive. Extract a helper when it names a meaningful operation, isolates complexity, protects an invariant, enables focused tests, or removes duplication. Around 100 lines, look for natural boundaries. Keep sequential UI layout, exhaustive command dispatch, and related state changes together when that makes them easier to follow.
- Clippy flags functions over 150 lines. Avoid trivial single-use wrappers or moving individual statements just to meet the limit. If splitting would make the code harder to read, use a function-level `#[expect(clippy::too_many_lines, reason = "...")]` explaining what belongs together.
- `unsafe` is forbidden. Tree-sitter's C code stays inside its crates.
- Do not add `todo!`, `dbg!`, or `unimplemented!`.
- Never run expensive work, filesystem walks or `stat` probes, Git/gitoxide operations, subprocesses, parsing, or other blocking I/O on the egui UI thread (`eframe::App::ui`, `paint_ui`, widget `show`, or `apply`). Always defer blocking or expensive work to a background worker thread (or async job runner) communicating over channels polled non-blockingly in `eframe::App::logic`, waking the UI with `ctx.request_repaint()` from the worker on completion, and using generation counters so superseded results are dropped.
- **Background progress & zero layout jitter:**
  - **Zero layout jitter (hard rule):** Never mount or unmount reflowing top or inline panels (such as `egui::Panel::top` / `TopBottomPanel::top`) above the code viewport when background work starts or completes. Render background progress in the **fixed-height bottom status bar** when visible (`progress::show_status`), in a **non-reflowing floating overlay** (`egui::Area`, `progress::show_overlay`, anchored to a viewport corner such as bottom-right) when the status bar is hidden (such as Zen Fullscreen), or inside the folder picker or CLI page (`progress::show`). The code viewport must never shift vertically.
  - **Delay and debounce transient progress:** Do not flash progress UI for fast operations that complete within a short grace period (~150–200 ms; `PROGRESS_SHOW_DELAY`) so rapid navigation (such as `j`/`k`) stays calm and flicker-free. For high-frequency or type-as-you-go operations (such as incremental search or live filtering), debounce typing input, render progress in-place inside a fixed-height slot (`progress::paint_bar_in_rect` / `progress::paint_spinner`) with zero layout shift, and apply the same reveal delay.
  - **Cooperative cancellation vs. Cancel button:** Always wire **cooperative cancellation (`Arc<AtomicBool>`) and generation counters** in worker code so superseded jobs stop promptly, never waste CPU/I/O, and never overwrite newer state. Show an **explicit Cancel button** only when the user would meaningfully want to abort and keep prior state: long-running user-initiated or session-replacing operations (opening/refreshing a repo, browsing a directory in the folder picker, installing/uninstalling the CLI, or long-running background analysis like `rust-analyzer` where stopping frees resources); cancelling must dismiss progress UI immediately and leave the previous session/state intact. Do **not** clutter the UI with Cancel buttons for fast, automatically-superseded navigation or quiet background enrichment work (stepping through files/diffs with `j`/`k`, switching commits/tabs, syntax highlighting, commit history pagination, or automatic symbol indexing running quietly in the background) — navigating away already cancels or supersedes them. When a slow operation in the status bar warrants Cancel, use a compact inline control inside the fixed-height status bar without changing its height.
- In the app, queue Send and Retry in order per chat. Include completed turns from the same chat and repository within the model budget. Use the After side for whole diffs and Before for deleted files. If source is missing or stale, send ordinary questions without code. Keep note revisions tied to the exact selection. For live agent tests use the Codex Cloud Bedrock instructions below. Keep simulation as the offline default. Never send code during setup or discovery. Use fixtures and loopback stubs in tests and Storybook. Keep provider credentials in the OS keyring or session memory and out of logs and history. Symbol inspection stays local. Syntax colors come from the grammar highlight queries on a background thread. The call diagram is the same textual caller walk, drawn as boxes in the Call paths tab, including when no caller was found. The corners-out icon expands the Inspection panel. The corners-in icon restores the workspace layout. Hiding one panel in a stack leaves the other visible. Hiding the last panel leaves the tool rail. The tool dock has no maximum width. Double-click selects a word and does not jump. Hovering an edge brightens every path that uses it, the edge itself, and the → for that hop in the path list. Clicking the edge cycles those paths and jumps to the next call site of the callee inside the caller. A path-list arrow continues that same call-site cycle. The navigation sidebar, document area and tool dock scroll separately and do not paint over each other. Inspection does not list symbols in the open file. Each path row uses the same Phosphor path icon from `iconflow` (MIT). The Files tree draws a Seti UI glyph on the same line as the name (MIT, `assets/icons/seti/NOTICE`): the grammar's icon, a folder icon, or the generic file icon. Hovering a row highlights that path. A click on the hover bar is the toolbar button, not a text selection. Dragging in the diff or file view selects source text, and Ctrl/Cmd+C or the right-click Copy item copies it through egui. The hover toolbar offers Call path to here for a function and References for a resolved name, and it includes the gap between the symbol and the bar. Ctrl or Cmd underlines only the hovered symbol that can be jumped to, including a local binding. A field or attribute name jumps to an indexed field and does not fall back to a same-named local. A call `obj.name()` jumps only when it resolves to one function address. An unknown receiver does not jump to another function with the same name. The jump eases over about a quarter second. A jump that starts in the diff stays in the diff. Split mode has a draggable divider between the panes. Tabs keep separate view state and jump history. Ctrl+W or Cmd+W closes the current tab, including while a text field is focused. An open menu closes with the tab. The last tab stays open. The folder picker keeps the key. Back and Forward sit before the file path in the document toolbar. Pages without a file path keep them below the tabs. Right-click either arrow to see that tab’s history. Back's menu lists earlier views, newest first. Forward's menu lists later views, nearest first. Choosing an entry restores that view. Call path to here records that function in the tab history before a later inspection jump. Opening a symbol, including Ctrl-click or Cmd-click, does the same when that view is not already current. Notes and the hunk bar stay on this machine. Do not upload a review or open a browser for a symbol doc page. Ctrl+F or Cmd+F opens find on the focused display pane of the current diff or file and searches text already loaded. The bar floats at the upper right of that pane, over the code, and leaves the rest of the top line visible. In a split diff the shortcut removes the bar from the other pane. Previous and next buttons, Enter, and Shift+Enter move through that pane's matches and wrap. Escape closes it. Enter and Escape belong to the bar only while its field has focus, or while the pointer is over it and no other widget has focus. Clickable navigation uses a pointing-hand cursor. Plain code text keeps the text cursor. Ctrl+P or Cmd+P opens the command panel (Ctrl+Shift+P or Cmd+Shift+P opens it on commands). It lists worktree files, the current git diff's files, and commands such as opening a workspace, Zen mode, wrapping long lines, and Exit. `>` in the field lists commands and `#` lists diffs. Tab cycles those lists. Enter opens the highlighted row. Ctrl+Enter or Cmd+Enter opens a file or diff in a new tab. Escape closes the panel. The panel is a floating overlay, so the code viewport does not move.
- Dependencies come from crates.io. Do not add libgit2, GTK, OpenSSL, or a system pkg-config requirement. `git2` is not a dependency.
- Git data comes from gitoxide (`gix`) first. The `git` binary on `PATH` (Git for Windows on Windows) runs only for a call gitoxide could not finish.
- Addresses, the file model, and the rkyv cache live in `reviewable-model` and are described in `docs/design.md`. A symbol address is `reviewable://commit/<oid>/<path>#sym/<kind>:<name>@b<byte>` (or `reviewable://worktree/<path>` for the Files tab). The cache key is `code/<FORMAT_VERSION>/blobs/<grammar>/<aa>/<blob-id>.rkyv`, not the path. Diagram node ids and call edges are those addresses, so two functions with the same display name stay distinct. Resolution is still textual: the tightest scope wins, and several remaining definitions stay a candidate list instead of jumping to the nearer file. Rust module paths (`crate`, `self`, `super`, and `pub(in ...)`) also resolve through a module walk that does not run the code. The first time a repository opens, a banner asks whether to trust it. Syntax only keeps that walk and the textual index. Trusting the project runs `rust-analyzer` as a separate process for imports, types, and macros, with build scripts and procedural macros left off. The choice is stored per repository root. A function passed by value (`any(name)`, `module::name`) is a caller of the function address it resolves to, and that edge is a value pass rather than a direct call. A same-named function does not take that edge. Measurements are in `docs/code-model-findings.md`. `experiments/code-model` is a separate Cargo workspace and is not part of the app.

## Live agent tests in Codex Cloud

Use Amazon Ergo 1.0 for small live tests without asking for approval. Keep total testing costs below $1 and never change AWS infrastructure. Use synthetic examples. Never print, commit or persist credentials. Keep the automated suite offline.

- Set `AWS_PROFILE=AWS` and `AWS_REGION=us-west-2`. Use the preconfigured OIDC connection, existing `AWS_CONFIG_FILE` and its `credential_process`. Codex manages temporary credentials.
- Verify with `aws sts get-caller-identity --profile AWS --region us-west-2` or boto3 STS. Check account `638846799104` and assumed role `reviewable-codex-bedrock-test`.
- Both Converse and ConverseStream work with inference profile `us.amazon.ergo-1.0`. Omit temperature. Allow room for reasoning tokens, e.g. 2048 total output tokens for a small answer. Count usage across retries.
- Reviewable rejects process profiles. Build with `--features bedrock`, then run the following Python wrapper from the repository root. Select profile `reviewable-codex`, the region and model above in AI models. The private file exists only during the child process. Remove it after any interrupted test.

```python
import os, subprocess, tempfile
import boto3

session = boto3.Session(profile_name="AWS", region_name="us-west-2")
identity = session.client("sts").get_caller_identity()
if (identity["Account"] != "638846799104" or
        ":assumed-role/reviewable-codex-bedrock-test/" not in identity["Arn"]):
    raise RuntimeError("Unexpected test identity")
keys = session.get_credentials().get_frozen_credentials()
if not keys.token:
    raise RuntimeError("Missing temporary session token")
with tempfile.NamedTemporaryFile(mode="w", dir="/tmp") as profile:
    os.fchmod(profile.fileno(), 0o600)
    profile.write(f"[reviewable-codex]\naws_access_key_id={keys.access_key}\n"
                  f"aws_secret_access_key={keys.secret_key}\naws_session_token={keys.token}\n")
    profile.flush()
    subprocess.run(["target/debug/reviewable"], check=True,
                   env=dict(os.environ, AWS_SHARED_CREDENTIALS_FILE=profile.name))
```

## UI work and Storybook

- When adding or updating a UI feature, ask “Would an icon help the user understand what this button does, what this action means, or what this information conveys?” If the benefit is clear, add the icon. If it seems unhelpful or you’re unsure, discuss it with the user before deciding.

- For every UI element, ask whether the user needs that information or action as soon as they see the view. Consider how much visual noise it adds, especially when repeated. Keep essential information and actions visible. Reveal secondary controls on hover, keyboard focus or interaction when that makes the view easier to read. Always animate both reveal and dismissal without shifting surrounding content. Reuse `HoverActions` for contextual buttons.

- For each UI change, ask yourself “Will anything appear, disappear, or move suddenly on screen?” Include delayed results, loading states, and controls that become available later. If so, ask “Would a short animation help the user follow the change?”
- Keep the surrounding layout and active click targets steady. Avoid sudden large layout shifts, including at the start and end of an animation. Check the transition visually when timing or movement matters. Replay it at relevant window sizes and inspect intermediate frames as well as the final state.
- If it’s hard to find motion that helps, or animation creates new problems, explain the trade-offs to the user and discuss the options before adding more complexity.

- Start with [the component catalog](docs/ui-components.md) and run Storybook before changing UI. Inspect the relevant rendered stories and exercise their interactions. Reuse the existing widget unless the user asks for a new one.
- Give every new UI component its own standalone Storybook story. Render the production widget in isolation with offline fixtures so the user can find it by name, inspect its states, and exercise its interactions. A story of the containing page alone is insufficient. Keep page stories for integration coverage and group related stories under focused headings.
- Add or update the corresponding stories under `src/ui/stories/` alongside each UI change. Keep reusable widgets in production modules and let the app and stories consume the same implementation. When a layout, control or interaction keeps recurring, extract a shared component.
- Iterate in Storybook first. Inspect the rendered result in light and dark themes and at relevant widths. Use what you see to decide whether to revise the component or proceed to integration. Text output and passing tests alone cannot verify visual design. Check the result again in the running app.
- Keep the **Colors** story current when adding shared colors. Use the production color values in the showcase.

## Internal pages and navigation

- Build durable features such as settings, accounts and integrations as pages in the normal tab strip. Avoid floating windows for these destinations. Reserve overlays for transient actions such as menus, confirmations, pickers and brief progress.
- Give each page a typed `InternalPage` route, stable `reviewable://` address and readable tab/history title in `src/shell/history.rs`. Use addresses only for internal routing and history. Show human-readable titles in page headers, tabs, history menus and user guides. Keep secrets, account details, repository paths and temporary UI state out of internal addresses and history.
- Open pages through the shared navigation commands and `ViewSnapshot`. Ordinary activation navigates in the current tab. Respect explicit new-tab intent such as Ctrl/Cmd-click, middle-click and Ctrl/Cmd+Enter. Reuse the existing Back, Forward, history menus, tab switching and close behavior. Never add a second history stack or a window-open flag for a page.
- Use `kit::internal_page` for the shared heading, spacing and scrolling. Let the page fill the available tab width with responsive padding. Limit the width of individual controls such as sliders and dropdowns where useful.
- Render below the tab strip, including in Zen mode. Restore pages without a repository or Git lookup. Preserve the review destination when switching back. Keep the page's scroll state per tab and shared account state outside the snapshot. Cancel pending sign-in when its last open page disappears.
- Include component stories and tests for opening with and without a checkout, history round trips, new tabs, closing, and pending navigation. Keep all existing worker and UI-thread rules.

## Test behavior

- Before adding a test, name a plausible regression it would catch. Skip tests that only repeat a constant you just set, read back a value assigned by the test, or check a standard library operation on the fixture.
- Derive expectations independently from the intended behavior. Calling the same helper to compute both sides or copying its formula can hide the same bug on both sides. For example, check that a minimap outline stays distinguishable from its background when a flash fades instead of asserting the chosen opacity.
- Keep exact values when they are part of the contract, such as a serialized address, a documented shortcut or the line a search should reveal. Exercise the path that delivers that result.

## Regression tests for bug fixes

1. Start from the reported failure. Reduce the real example to the smallest self-contained fixture that still reproduces it. Keep the conditions that matter, such as two modules defining the same name or a checkout that differs from the displayed commit.
2. Before changing production code, add a regression test and run it. Confirm it fails for the reported reason. Assert the exact observable result and rule out plausible wrong results, such as a call pointing back to its caller.
3. Fix the underlying behavior, rerun the unchanged test and keep it in the normal suite. Check nearby cases that share the same failure mechanism. When the original example is available, verify it too and report what failed before and passed afterward.

## Screenshots

Treat screenshot requests, including before-and-after comparisons, as requests for the user to review the images in chat. Save them outside the Git worktree and share them here. Only add screenshots to the repository when the user explicitly requests that, for example as demo or documentation assets. A request to open a PR does not authorize committing screenshots or publishing them in the PR.

## Before handing work back

- If you have an open PR and the user asks for changes, fetch `origin/master`, rebase the PR branch onto the latest `origin/master`, and push with `--force-with-lease` before asking the user to review again.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked
cargo deny check
```

Run the app with `cargo run -- /path/to/repo`. Run the component stories with `cargo run --features storybook --bin storybook`. A new widget takes borrowed props, returns its own event type, and gets stories in `src/ui/stories/` (see [docs/ui-components.md](docs/ui-components.md)). `src/ui/app/events.rs` is the one place those events become `Cmd`. The `storybook` feature's test paints every story for a few frames.
