# Reviewable


<img src="docs/reviewable-demo.gif" alt="Reviewable demo" width="1280">


Makes code review so enjoyable, you'll beg for more.

See the [proposed glossary](GLOSSARY.md) for shared terms used in issues and code reviews.

## Features

- **Secure by default.** You shouldn’t have to trust a project to review it. Opening a fresh clone in Reviewable won’t run its code on your machine.
- **Call path to here.** The Call paths tab maps callers by file. Green marks the target. Caller files and their outgoing lines shift from cyan through blue to muted lavender with distance. Hop labels count the fewest calls from each file to the target. Choose **Layered** or **Radial**, change **Layers** from the default of six to as many as 20, or use **+N** and **−** to expand and fold individual branches. The map stops at 96 links and limits callers per function. Analysis can miss indirect calls and dynamic dispatch. Scroll to zoom and drag to pan.
- **Follow a route.** Hover a call to preview it or click to pin it. An amber pulse follows the numbered calls in order. Other routes through the selected call stay highlighted. **Route** cycles through available paths. A **+** after the count indicates a limited search. Use **←** and **→** to step between calls, double-click a line to zoom to its other end, or press **Esc** to clear the route. In the bottom strip, click a function to open its definition or an arrow to cycle through call sites. Right-click a function to make it the target, focus it on the map, or open its definition.
- **Jump to the call.** Click a path and land on the line that called it.
- **Zen mode.** Vim-like keys and a nav map. H, J, K, and L move through the changes.
- **Back and forward.** Each tab keeps its own history. The arrows sit beside the file path. Use Alt+Left or Alt+Right to navigate, or right-click an arrow to jump to a specific view. Drag a tab to rearrange it. Release outside the strip to cancel.
- **Highlight a name.** Hover lights one binding. Pin a color and it stays on that symbol while you scroll.
- **Minimap.** On a long file the change is a small mark. Click it to jump there.
- **Deep GitHub integration.** [Connect your GitHub account](docs/github.md) and see which repositories you have granted access to. Local review works without signing in.
- **PRs.** Review GitHub pull requests, commits, changed files, checks and discussion. Under **Settings → Pull requests → Page width**, **Auto** centers Overview, Commits and Review and uses 75% of the pane with a target of 1,080–1,440 points. Choose **Custom** to drag or type a maximum of 720–2,560 points, or **Full width** to use all available space. Narrow panes always fit the window. Diffs always use the full pane. Use **Prev hunk** and **Next hunk** to cross file boundaries in either PRs or Git.

**PRs** opens by default. Choose **Connect GitHub** in **PRs** and follow the [GitHub App sign-in steps](docs/github.md). If the repository is missing, choose **Manage repository selection**. Reviewable checks the GitHub.com remote (preferring `origin`) against the connected repositories and lists up to 100 open PRs. Select **Git** for local review without signing in.

Select a PR or expand its commits, then choose a changed file. Before fetching content from an untrusted PR author, the PR access prompt asks whether to review once or trust the author for this repository. Revoke access in **Settings → Trusted PR authors**. This choice leaves local project trust unchanged.

Opening a changed file loads the full source at the Before and After revisions. **Unified** shows the complete After file with additions in green and deletion markers. Click a marker such as `-5` to see deleted lines. Drag the grip on the left edge to move the popup up or down. Release it to snap to the nearest line. Drag the top or bottom edge to resize it. Set the opening height in **Settings → Code → Deleted lines popup height** (1–100 lines, default 13). Short deletions fit their contents. Reopening restores the original position and configured height. **Split** shows both versions. Ctrl/Cmd-click or middle-click a file to open it in a new tab. Back and Forward revisit files within a PR, commit or range. Click a symbol to inspect it in the **Inspection panel**. Hover over a symbol for 350 ms to choose **Call path to here**, **References**, or **Definition**. Hold Ctrl or Cmd to skip the wait. Change **Settings → Code → Symbol hover delay (ms)** or set it to 0 for immediate actions. **Definition** jumps to the symbol when there’s a single target. Right-click a variable to keep its uses highlighted. The After side supports cross-file navigation once its syntax index is ready. The Before side supports inspection within the open file.

While a PR tab is active, **Git** shows the PR commits and changed files. Choose a commit or range to review its changes, or click the branch comparison to return to the whole PR. **Files**, **Search**, and Ctrl/Cmd+P use the selected commit, the range’s head, or the PR head. The sidebar shows the PR number and revision. Choose **Working tree** to return to local files. No checkout is performed.

Reviewable fetches missing PR and base objects through the matching Git remote. Git access must work independently of the GitHub App sign-in. Changed files, diffs, search and navigation read the pinned local Git objects. Review once uses a temporary bare repository. Trusted reviews reuse your repository’s object store and syntax cache. The snapshot skips symlinks, submodules, common build directories and files larger than 1 MB. Search and indexing use text files. If the tree is incomplete or exceeds 20,000 eligible files or 64 MiB, the sidebar reports the limit and keeps local results out of the review.

In the full diff of a GitHub PR, click or drag line numbers to review a line or range. Select the line link to highlight the range. Click **Reply** beneath a thread to open its editor. The caret collapses the conversation. **Resolve** and **Reopen** update the thread on GitHub when you have permission. **Comment now** and **Reply now** publish immediately on GitHub. Press **Ctrl+Enter** (**Cmd+Enter** on macOS) in the editor to do the same. If you have a pending GitHub review, submit it before posting a comment or reply directly. On open PRs, **Add to review** or **Shift+Enter** sends the comment to your private pending GitHub review. The trash icon asks for confirmation if the draft contains text.

For lines outside the GitHub diff, Reviewable posts a file comment with the selected code and a link to those lines. It displays that thread inline on the matching revision. Turn this off in **Settings → Pull requests** to require an in-diff selection. [How range correction and file comments work](docs/github.md#comments-outside-the-github-diff).

The badge beside the PR state summarizes submitted reviews. Hover over a dot beside **Review** to see who reviewed the PR and their decision. Open **Review** for the full list of loaded reviewers and your pending comments and replies.

The PR list shows your pending comment count. Select it to open **Review**. Choose **Comment**, **Approve**, or **Request changes**, add a summary if required, then choose **Submit review** to publish. If GitHub declines a submission, the text stays available to edit and retry.

In Zen, press **C** on a hunk for **Review comment** or **A** for **Ask AI**. Both select all changed lines on the active side and focus the editor when available. After submitting or dismissing the editor, press **J** or **K** to move directly to the next or previous hunk. Review comments still require a writable PR diff. For an addition or deletion, Zen switches to the side with the change if needed.

At hunk level, **Tab** and **Shift+Tab** cycle through Unified, Split right and Split left. Press **L** on a hunk to enter lines. The rounded hunk outline becomes a horizontal band with a solid leading edge. Press **V** and extend a line selection with **J/K**. **L** on a visual line selection opens its actions.

Press **Tab** or **Shift+Tab** to switch between lines and free-form navigation. In free-form mode the block marks one character. **H/L** move left and right, **J/K** move between source lines and remember the column, **W/B** move by word, and **0/$** jump to the first or last character. **V** toggles a selection that includes both endpoints. **Esc** clears it, then returns to lines. Switching to lines with **Tab** expands a partial selection to whole lines.

Press **C** to comment or **A** to ask AI at the cursor or on a selection. Ask AI quotes the selected characters and includes surrounding lines. GitHub attaches comments to the enclosing lines. After submission the cursor stays at the moving end in the same mode. You can keep navigating and composing while a comment sends.

In Zen with word wrap off, press **←** or **→** to scroll eight columns without moving the cursor or selection. Vim’s **zh** and **zl** scroll one column left or right. **zH** and **zL** scroll half a pane. In split diffs only the focused pane moves. Bare **h** and **l** keep their navigation actions.

Zen navigation keys hide the symbol toolbar while the mouse stays still. Move the pointer or click to use it again.

The diff loads up to 100 threads with up to 100 comments each and displays current line threads. Reviewable fetches every page of pending comments, including outdated ones. Unsent text stays in memory. After a PR merges or closes, you can still comment, reply, edit, delete, and resolve or reopen threads in the full diff when GitHub permits it. Individual commit comparisons and local files remain read-only for line reviews.

Click a commit and Shift-click another to compare them. Ctrl/Cmd-click toggles a comparison endpoint. Reopening a PR shows its cached content while Reviewable checks GitHub for updates. Reviewable preloads nearby diffs and syntax colors and keeps recent files and commit comparisons in memory.

In Zen, Tab switches between PRs and the selected PR’s commits. J/K move through either list. In commits, press V to anchor a range, move to the other endpoint, then press L to open the comparison. In a diff, J/K move between highlighted hunks, Tab switches layouts and H returns to the list.

**Comment on GitHub** posts to the PR. Use the arrow beside **Merge pull request** to choose among the repository’s allowed merge methods. Reviewable asks for confirmation and checks the reviewed head SHA. Select **Delete source branch after merge** to request cleanup as part of that confirmation. After merging, the review stays open and the PR disappears from the open list. **Delete branch** asks for confirmation before removing the source branch on GitHub. It is available for unchanged branches in the same repository when you have write access, excluding the base branch, default branch and branches with open PRs.

Under **Settings → Pull requests**, you can check the cleanup box by default and separately opt into deleting the matching local branch. Both settings start off. Local cleanup requires a confirmed remote deletion, a merged PR, and an unchanged local branch that is not checked out in any worktree.

## Inspection and the AI panel

Choose **Inspect** on the tool rail. Use **Call paths** and **References** to revisit inspections. The blue underline follows the visible tab. A green dot marks the conversation that receives inline questions. Select **+** to start another chat, or use **History** to reopen a conversation with its draft.

Select text in code, a pull request, or a Markdown preview and right-click. Choose **Explain** to send the selection and its source to the current model. Choose **Add to chat** to attach a read-only quote to your draft. You can add more quotes, remove one with **×**, and type your question below them. Submit sends the question, the quoted text and the source labels. Click a linked source in the conversation to return to it. Retry uses the saved quotes when you move between views in the same repository. A dependency source link works only during the session that opened it.

If the model includes a separate thinking block in its answer, expand **Thinking** to read it.

**AI models** are shared across projects for your user account. Reviewable
stores provider settings, display names, CLI model choices and permissions in
`model-registry.json` in its local user data directory. Each window loads these
settings at startup. The last model choice lives in `last-model-selection.json`.
Earlier registry, selection and chat files remain untouched. Set up models
again after this format change. Remembered Codex sign-ins and executable
approvals are independent and can survive a registry reset.

Click a PR or reviewed file reference to jump there in Reviewable. Right-click
and choose **Open in browser** to visit GitHub. **Copy Markdown** keeps the GitHub URLs.
In chat, choose **Expand** to read an annotation alongside its tool history.
The annotation in the code view shows progress only while the request is running.

Use **Add model** to choose a provider. For an API provider, check the endpoint,
enter your key if required, choose a model and select **Save model**. Codex
and Grok guide you through sign-in. Each CLI provider has one **Edit** action for all of its models.
Use **Edit** or **Remove** on individual API models. The **More**
menu on API models includes duplication, reordering and disabling.

**Tool permissions** are under each connected CLI provider and in each API
model editor. Set **Review files and diff** and **Public web** separately.
New configurations open with both set to **Allow**. The model can read
review files and fetch public URLs without asking. URLs can contain private
data. Choose **Ask each time** to review requests or **Off** to disable a lookup.
These settings apply to additional [lookups](docs/ask-ai.md#review-tools).
Submitting still shares the question and its attachments.

Reviewable remembers your last model choice across projects and restarts. A CLI model becomes available after its provider reconnects. To pin an API model for new chats, choose **Default** in **AI models**. Choose **Use last selected model** to follow the picker again.

**CLI providers (experimental, Unix and Windows)**. On Windows, use the native `codex.exe` or `grok.exe`. You can set up a provider before opening a repository. Choose
**Project → AI models… → Add model** and select **Codex CLI** or **Grok Build**. Choose **Find codex** or **Find grok**
and confirm the path points to the official Codex or Grok Build CLI. Reviewable checks the protocol after approval. Choose **Sign in with browser**.
Move models from **Available** to **Selected** using the arrow on each row.
Edit the display name on the right or leave it blank for the suggested name.
Choose **Save** for a new provider or **Update** when editing.
Move a model back and choose **Update** to hide it without signing out. Use **Refresh models** to
check the signed-in account again if a model is missing. In chat and annotations, click the model name to choose a model
and, where available, its reasoning effort in the same popup. Effort applies to this model across
the window. The picker starts at the provider’s advertised default. If no
supported default is reported, choose **Auto** to let the provider decide.
With a remembered Codex sign-in, the picker shows the last verified levels
and default offline. On reconnect, the live default applies unless you picked
another level in this window.
**Send** and **Retry** share your question
and attached code immediately, without a second confirmation.
The CLI sends it to its cloud service and uses your account's quota.
**Remove** ends the connection, clears the provider’s model settings and removes any saved Codex login. Each question starts
a fresh conversation. The app leaves your terminal login alone.

Each **Find** button looks for a saved CLI, then searches `PATH` and
desktop fallback locations (including NixOS profiles). To pick another file,
choose **Custom path…** and **Check path**. Verify the resolved executable.
Use **Approve once** for temporary access. **Approve and remember**
saves the preferred CLI across restarts. For Codex, sign in once after
choosing this option. On Windows, Reviewable encrypts the login with
your Windows account using DPAPI and saves it in local app data. Other platforms
use the OS keyring.
Your selected models appear at startup, even offline or without a checkout. Codex starts
and verifies your account, quota and model list when you first **Send**, **Retry**
or **Refresh models**. If the connection fails, retry when you are back online.
Grok sign-ins and Codex logins that could not be saved last for this window only.
A changed executable requires fresh
approval. Checkout-local CLIs are blocked. Check the protocol
requirements and billing restrictions in [CLI provider support](docs/cli-providers.md).
The adapters have only been tested offline. Try a synthetic question before sharing code.

Use **Ask AI** in the toolbar for a whole file. For a line or range, click or drag the line numbers and choose **Ask AI**. In Unified, open a deletion marker and right-click the deleted text to ask about the Before lines. Switching between **Ask AI** and **Review comment** keeps the same inline draft. In **Ask AI** and the AI panel, press **Enter** to send or **Shift+Enter** to insert a line break. **Send** and **Ctrl/Cmd+Enter** also send immediately. Select a configured model before sending. Choose **Project → AI models…**, open **Manage AI models** in the picker, or search for **AI models** in the command panel. Add a preset or enter a Chat Completions API root, for example `http://127.0.0.1:11434/v1` for Ollama. Enter an installed model ID or use **Test and list models**. Hosted presets link to provider key pages. Choose session-only storage if the OS keyring is unavailable. Duplicate a saved model to reuse its connection.

Reviews with an API provider require [native tool calling](docs/ask-ai.md#review-tools). Choose a model that supports Chat Completions function calling or Amazon Bedrock Converse tools. Each review part can make up to four non-streaming tool requests. Tools can read and search the attached selection, propose notes or revisions, and render diagrams. Expand a **Tool** row in **AI request console** for arguments and results. Copied logs and request exports include tool names and statuses. Arguments and results stay in the recent view, though the dialogue itself can contain the same code.

When a code name shows a navigation or type toolbar, choose **Explain with AI** to ask the current chat model for a short explanation in simple English. A click sends the name and nearby lines from that side of the file. When available, it includes up to 80 lines of the definition in the same file. Hovering alone sends nothing. The answer appears in the AI panel and stays linked to the name.

Send just `?` to a configured model for a plain-language explanation of selected code or documentation. To request an inline note, select the expression, choose **Ask AI** with a configured model and ask “Annotate this expression and explain what happens if it fails.” You can also request several notes on a range or a Mermaid diagram. Review the quoted text, line and column, then choose **Show inline** to keep an individual note on the Before or After side. Notes stay local. Reopen the same source to restore a dismissed note. If a quote occurs more than once, try a smaller selection.

To revise a local note, open its reply editor, select a configured model and check **Revise this note**. Ask for a change, for example “Explain why the second call returns nothing.” The request includes the current note and its selected code with surrounding context. Choose **Replace note** to accept the wording on the same code. Open **Version history** and choose **Restore** to bring back any earlier version. Restoring also saves the version you just replaced.

Click **AI request console** in the status bar or choose it from Ctrl/Cmd+Shift+P. Drag the top edge to resize the bottom panel while keeping your review open. Inspect the last 16 API and CLI requests in this window. Expand **Dialogue** for system instructions, user text and assistant output, **Request JSON** for the body (logical Converse input on Bedrock), or **Event log** for timing and failures. Copy includes the full text. Traces may include private code. **Clear finished** removes completed traces, including failed and cancelled attempts. Closing the panel keeps the draft and traces in memory and lets active requests continue. Narrow windows switch between **Requests** and **Raw request**.

Use **Copy logs** on a request to paste a troubleshooting prompt into an agent. Choose **This request** or, for Ask AI, copy the recent requests from the same chat in chronological order. These reports include protocol, local model number, streaming mode, byte counts, timings, status and errors. They omit dialogue, configured names, provider model IDs, endpoints and request bodies. Protocols and errors can still identify the provider. **This request with dialogue** adds the full system message, user message and available answer, including partial output. Check for private code and prior chat before sharing. Copying only writes to the clipboard.

Choose **Export requests** to include every API and CLI request made in this window, across all Ask AI chats and raw requests, in start order. The list shows up to 16 recent requests. Older requests and their dialogue stay in memory for export until **Clear finished** or window close. Clearing keeps pending requests. Saved chats from earlier windows are outside the export.

**Copy all requests** puts a troubleshooting prompt and JSON on the clipboard. Wait for **Requests copied** before switching apps or starting another action, which cancels a pending copy. **Save requests as JSON** writes a new `reviewable-ai-requests-*.json` file in Downloads (or your home folder if unavailable) and shows its path. Choose **Diagnostics only** to omit message content. **Include full dialogue** adds system instructions, submitted prompts and available model output, including partial replies. Review for private code before sharing.

In **Raw request**, choose a saved API model and enter the exact user message. Leave System empty to omit it or choose **Load review prompt** and edit it. **Send raw request** sends immediately with the saved model options. No source or history is attached, no actions run, and the exchange stays out of saved chats. Use **Reset draft** to clear the inputs.

Ask a follow-up while a reply is in progress. Questions wait in order above the chat input. Hover over a queued question to edit or cancel it. Editing pauses that question and those behind it until you save or discard the edit. Wait for queued questions or cancel them before closing the tab. Closing the app cancels unfinished work. The first question and pull request title give each tab a short local name. Right-click a tab to rename it.

**Each follow-up shares completed turns from this chat and repository with the selected model**, even when you switch providers. This can include earlier source excerpts. Start a new chat with **+** to keep a question separate. Older turns drop out as the model's context fills. Hidden reasoning, tool logs and chats saved before this feature stay local.

**Reply** on an AI annotation links your question to the last completed answer on that local note in the active chat and repository. If the answer has fallen outside the context window, Reviewable tries to include a short excerpt. The model must ask each time it wants to [look up older turns](docs/ask-ai.md#chat-turns-and-replies), even with **Review files and diff** set to **Allow**. This can share earlier questions and answers with the selected provider. Choose **Off** to disable these lookups. Recent chat history and reply excerpts still accompany questions.

Direct chat starts with the question. A model can request more context according to its tool permissions. Inline questions include the displayed lines. For a whole diff, Ask AI sends the path, added and removed lines, and nearby context. Tools and annotations use the After file, or the Before file for a deletion. This can share removed text with the provider. To ask about specific removed lines, select them on the Before side. If the source is missing or no longer matches, Ask AI omits the new source and labels it **Question only**. The model can ask you for more context. Ask AI splits larger reviews into [context-sized parts](docs/ask-ai.md#large-reviews). Each send covers up to eight parts. Choose **Continue AI review** for the next group. The 64 KiB limit still applies to raw input and individual questions. Gateways and loopback servers can forward code, and requests can incur charges even when cancelled. History stores questions and answers locally in plaintext. Removing a model does not revoke its key at the provider. For failed or cancelled requests, **Retry** resends the question to the original model using the current matching source. Revising a note requires its original selection to still match.
For OpenRouter, select its preset and choose **Connect with OpenRouter**. Authorize in the system browser, return and save the model. This creates a user-owned key billed to your OpenRouter credits. If a local callback is unavailable, enter a key manually. Revoke unused keys in your OpenRouter account.
Build with `cargo run --features bedrock -- /path/to/repo` to enable **Bedrock**. Choose a direct AWS profile, region and Converse-compatible model ID or inference profile ARN. For IAM Identity Center, run `aws sso login --profile NAME` first. Grant `bedrock:InvokeModel` or, for streaming, `bedrock:InvokeModelWithResponseStream`. Reviewable does not import AWS secrets.

See the [provider research and implementation plan](docs/ask-ai.md) for proposed local and hosted model support.

Submitting replaces the editor with the pending answer. If you also typed a review comment, reselect the same range on the same side to resume it. The minimap shows AI annotations in violet and review comments in amber.

Inline AI notes and review comments align their text with the code and place a slim accent in the gutter. They wrap within 800 points on wide screens. To extend them to the right edge, turn on **Use the full width for inline annotations** under **Settings → Code**.

Click an underlined model to return to its chat turn. Click a source location in chat to find the code. Dismissing an AI annotation leaves the turn in chat history. **Restore in code** becomes available when the matching source is open.

Reviewable stores chats, notes, source locations and inline answers in
`chat-and-notes.json` in its local application data directory. A new build starts
with empty chat and note history when only older files are present. It leaves
those files untouched. This file is plain text. Avoid entering secrets. Only one
running instance can save chat and note history at a time. A second instance keeps
chats and notes in memory until it exits.

## Coming soon

- **GitLab and Amendable.** Support for additional forges is planned.

Symbol inspection runs locally without calling a language model. Syntax-only call paths and definitions rely on identifier matches.

## Sponsor

Reviewable is built by [Launch Platform LLC](https://launchplatform.com) for

<p align="center">
  <a href="https://amendable.io"><img src="assets/amendable.png" alt="Amendable" width="280" /></a>
</p>

[Amendable](https://amendable.io) is Git storage for the AI era. It gives you on-demand repositories, an HTTP API, and a simple web UI for browsing code. Agents and products create repositories when they need them.

The code still has to be read. Reviewable is the desktop app for that reading, and it is open source under the MIT license.

## Windows

Install these three tools, then open a new terminal so `git` and `cargo` are on `PATH`.

1. [Git for Windows](https://git-scm.com/download/win). In the installer, choose "Git from the command line and also from 3rd-party software". Git for Windows is only the fallback. The app reads the repository with [gitoxide](https://github.com/GitoxideLabs/gitoxide) first. If one call cannot be finished that way, that call uses the `git` binary.
2. [rustup](https://rustup.rs/). The Visual Studio toolchain is the one you want on Windows. This repo pins Rust 1.99.1 in `rust-toolchain.toml`. The first `cargo` command in the repo asks rustup to install that toolchain (stable is fine as the default; the pin overrides it here).
3. [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the **Desktop development with C++** workload. Tree-sitter compiles its grammars as C, and that workload provides the compiler. You do not need GTK, OpenSSL, pkg-config, or libgit2.

Then:

```bat
git clone https://github.com/LaunchPlatform/reviewable.git
cd reviewable
cargo fast C:\path\to\your\repo
```

For an optimized build, use `cargo run --release --bin reviewable -- C:\path\to\your\repo`. Choose **Project → Open project** (Ctrl/Cmd+O) to browse folders, filter by name or enter a path with the pencil button. Select a repository and click **Open project**. Double-click a repository to browse inside it.

The Project menu also lists recent checkouts, **Reload project** (Ctrl/Cmd+R), **Go to file** (Ctrl/Cmd+P), **Command palette** (Ctrl/Cmd+Shift+P) and **Settings** (Ctrl/Cmd+,). Recent paths stay in local settings. Use the monitor, sun or moon button in the upper right to choose **Match system**, **Light** or **Dark**.

Press F10 to open **Project**. **Edit** offers clipboard actions, **Find in file** (Ctrl/Cmd+F outside Zen), **Search in project** (Ctrl/Cmd+Shift+F) and next/previous match (F3/Shift+F3). Select all (Ctrl/Cmd+A) targets the focused text field or code pane. Source files remain read-only.

In **View**, use Alt+1 for unified and Alt+2 for split diffs. Toggle word wrap with Alt+W, the sidebar with Alt+S and the tool panels with Alt+C. These shortcuts leave focused text inputs alone. Opening project search restores the sidebar. Alt+Z toggles Zen mode. F toggles fullscreen independently. In Zen, **Edit → Comment** (C) and **Edit → Ask AI** (A) use the current hunk, line or selected range.

Markdown opens in **Preview** (Alt+3), including read-only files. In a diff, deleted words are struck through and additions are underlined. A margin bar marks an edited paragraph. Changes to structure, formatting and code retain separate before and after blocks.

**Source + Preview** (Alt+4) pairs numbered Markdown source with rendered revisions. Hover either pane to outline matching blocks, including unchanged context. **Unified** (Alt+1) and **Split** (Alt+2) show the source diff.

In Zen at file or hunk level, press **Tab** to cycle through Preview → Source + Preview → Split → Unified or **Shift+Tab** to go back. In **Settings → Markdown views**, reorder the views to change the cycle and choose which view opens first. Read-only files have a separate Preview or Source preference.

At hunk level, **J** and **K** move between changes, including in fullscreen. On wide screens, Preview shows line numbers in the left margin and the change number on the right. Opening Find, navigating to a source line or starting a comment returns to source.

The viewer title shows the file type and, for files in the current comparison, the change status and available line counts. When space is tight, the title stays on one line. Hover the filename for the full path and change details. Hover the status to see its meaning and the previous path for a rename. Toggle **Zen** in the upper right beside the theme control, then choose **Full screen** or press F.

This prototype was built and tested on Linux (`cargo build` with the pinned toolchain). It was not run on Windows.

### Faster iteration after a pull

Run `cargo fast` from the Reviewable checkout so Cargo can find the alias in
`.cargo/config.toml`. To open the checkout itself, run

```bat
cargo fast .
```

The first run builds dependencies in a separate directory (`target/fast` by
default). Keep it between pulls so Cargo can reuse the work. This profile keeps
incremental compilation and debug assertions, but skips debug symbols to reduce
compile and link time on Windows. Use `cargo run --bin reviewable -- .` when you need
debugger support or detailed backtraces.

On x64 Windows MSVC, the alias uses Rust's bundled LLD linker. Switching
linkers can rebuild dependencies once. Close the previous fast build before
rebuilding on Windows so Cargo can replace the executable.

The alias reports `local` in diagnostics so a Git revision change alone
doesn't rebuild the app. For a revision-stamped build with the default
linker, use `cargo run --profile fast --bin reviewable -- .` instead.
Cargo's `Finished` line shows how long the build took.
The time from `Running` until the window appears is launch time.

### Preview a trusted GitHub branch or pull request on Windows

From the root of a Reviewable checkout, use 64-bit Python 3.11+ with Tk
and `psutil` available in isolated mode. Install once per checkout and
repeat the install after updating the launcher.

```powershell
python -I scripts/preview.py --install
.\preview 123
.\preview new-awesome-feature
.\preview
```

The same install adds `preview-storybook.cmd`. Run the installer again if
you already have only `preview.cmd`. Use a PR number or branch to open
the Storybook catalog, list examples, or review a selection in order.

```powershell
.\preview-storybook 123
.\preview-storybook new-awesome-feature --list
.\preview-storybook 123 --review --component "PR stack" --story "Open dependencies" --component "Pull requests" --story "Overview and changed files"
```

Use **Next** and **Previous** to step through the review. You can reuse
everything after the standalone `--` in a Storybook Cargo command.

Open as many Storybook windows as you need, including while the app preview
is running. Each uses a separate detached worktree and Cargo output directory.
Your checkout, uncommitted files and app preview stay in place. A new concurrent
window needs a first build. Closing it removes its clean worktree and keeps the
build cache under the Git directory for reuse. Storybook refreshes its last
target when you omit the PR or branch and the source checkout is unchanged.
Otherwise it follows the current branch or detached app preview.

To [capture diagnostics](docs/diagnostics.md#capture-one-run-for-sharing)
for one preview, use a new file outside the checkout. Reinstall the launcher
after updating `scripts/preview.py` so the local copy accepts `--log-file`.

```powershell
$log = Join-Path $HOME "reviewable-$(Get-Date -Format yyyyMMdd-HHmmss).jsonl"
.\preview 123 --log-file "$log"
```

The app writes the file locally. Close the preview and review it before sharing.
Omit `--log-file` on the next run to stop capturing.

Only preview code you trust. Cargo can execute code from the target during
the build. Close the previous **app** preview before running `.\preview` again.
The app command fetches the PR head
or remote branch from `github.com` (or `origin` if absent), stashes staged,
unstaged and untracked changes, then checks out the commit detached and
runs the fast build. Ignored caches and local branch tips stay in place.
Without arguments it follows the current branch's configured upstream,
falls back to the same branch name, or refreshes the last detached preview.
To recover edits, switch back to the original branch and use
the printed `git stash apply --index` command.

In `LaunchPlatform/reviewable`, the app preview opens the matching PR when the
open PR list loads. A branch preview matches the exact head branch in that
repository. If there is no unique match, the current view stays open.

The version button at the bottom right shows “Preview” on preview builds.
Hover over it to see the target and short commit ID. PR previews include the
branch name when an authenticated GitHub CLI confirms it for the fetched
commit. Older builds get a click-through Windows overlay. The installer
keeps both launchers and `.reviewable-preview.py` local via Git's info/exclude
so they survive switching branches. Run `python -I scripts/test_preview.py`
to test switching against a disposable local remote.

## Linux, macOS, or WSL with devenv

[devenv](https://devenv.sh/getting-started/) provides Rust, rustfmt, clippy, a C compiler (`cc`), pkg-config, and git. `rust-toolchain.toml` still selects 1.99.1 when the shell's cargo is rustup.

```bash
devenv shell
run /path/to/repo
```

`run` builds Reviewable and opens it. Use `storybook` to open the component catalog or `storybook --list` to list stories. To launch Reviewable without staying in the shell, use `devenv shell -- run /path/to/repo`.

On Linux, devenv configures a native Cargo runner that supplies Wayland, X11, keyboard and graphics libraries when a binary starts. After updating, open a fresh `devenv shell` or run `direnv reload`. With `cargo run --features storybook --bin storybook`, look for `reviewable-gui-runner` in Cargo’s `Running` line.

With [direnv](https://direnv.net/), `direnv allow` once, then `run /path/to/repo` from the repo directory.

Without devenv, a system install of Rust 1.99.1, a C compiler, and git is enough:

```bash
cargo run -- /path/to/repo
```

## Troubleshooting

[Capture detailed diagnostics for one run](docs/diagnostics.md#capture-one-run-for-sharing)
with a new file in your home folder.

```sh
cargo run --bin reviewable -- --log-file "$HOME/reviewable.jsonl" .
```

Reproduce the problem, close Reviewable and inspect the file before sharing.
The same command covers app navigation, background jobs, Git, GitHub and Codex.

## Optional language servers

Trusting a checkout allows installed language servers to run project tools and read
project configuration. Use **Syntax only** for unfamiliar code. Install servers on
the host and restart Reviewable after changing PATH. Reviewable does not install
servers or dependencies. Each language can fall back to syntax independently.

| Sources | Server on PATH | Setup |
| --- | --- | --- |
| Swift | sourcekit-lsp | Swift 6.1 or later, writable module cache and a supported build description |
| Python | pyright-langserver | Pyright and Node |
| Go | gopls | Local Go toolchain and module cache |
| Java | jdtls | Eclipse JDT LS launcher and compatible JDK, tested with JDK 21 |
| TypeScript and JavaScript | typescript-language-server | Node and TypeScript with tsserver.js. Optionally set REVIEWABLE_TSSERVER to its absolute path. |
| C and C++ | clangd | Compilation database recommended for project flags and includes |
| C# | csharp-ls | Compatible .NET SDK and MSBuild project |
| Kotlin | kotlin-language-server | JDK and locally available project dependencies |
| Ruby | ruby-lsp | Ruby with the server gem and project bundle prepared |

These servers use the trusted local checkout, including for eligible PRs whose
language inputs match it. They can refine definitions, references and caller
paths. Hover shows a compact signature. A linked type requires server support
and an unambiguous local declaration in the signature. See the
[language audit](docs/language-services.md) and [additional languages](docs/extended-grammars.md) for coverage and limitations.

## Rust type hover

Trust a project only if you are comfortable running its language server. Reviewable
uses rust-analyzer offline with build scripts and procedural macros disabled. In a
trusted checkout that uses rustup and has a lockfile, prepare the toolchain and
Cargo cache before opening the review.

```sh
rustup component add rust-analyzer rust-src
cargo fetch --locked
```

For local reviews run those commands in the project. PR snapshots omit repository
toolchain overrides. Check `rustup show active-toolchain` outside the checkout and
install the components for that toolchain too if it differs. Fetch dependencies
from a trusted checkout matching the After revision.

Rust type hover requires **project trust**. For a **PR snapshot**, it also
requires **PR author trust**. **Review once** and the **Before** side of a
diff use syntax only.

When Cargo reports missing dependencies, the **symbol hover toolbar** offers
**Download dependencies** and **Copy command** if the project root contains
both `Cargo.toml` and `Cargo.lock`. Choose **Allow once** to run
`cargo fetch --locked` for the active revision. Cargo may contact registries
and Git hosts. The Rust language service stays offline.

To fetch manually, run the copied command in a trusted checkout matching the
active file or the **After** revision of the diff. Then choose **Retry**.
Reviewable reloads the Cargo workspace in the existing rust-analyzer process,
retries the active hover and refreshes the Rust results in the symbol index.
You can cancel from the progress indicator. If navigation refresh stops after
the type appears, choose **Retry navigation** to refresh definitions offline.

For other unavailable types, **Retry** repeats the hover query. If standard
types such as `Option` are missing, check `rust-src` and reopen the project
or PR after installing it.

## Indexing performance

Reviewable sizes indexing and rust-analyzer workers from available CPUs. See [worker settings and checkout benchmarks](docs/performance.md#opening-a-checkout-and-indexing-symbols) to tune concurrency, limit Rust queries or measure opening time, CPU use and peak memory.

## Checks

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
cargo test --workspace --locked
```

`--all-features` turns on `storybook`, which builds the component stories and the test that paints every story. The second `cargo test` checks the default build without them.

## Storybook

Storybook runs offline with fixture data. Browse **Components** for individual widgets, **Integrations** for pages and workflows, and **Foundations** for shared colors.

```bash
cargo run --features storybook --bin storybook
cargo run --features storybook --bin storybook -- --list
cargo run --features storybook --bin storybook -- --component "Code annotations"
cargo run --features storybook --bin storybook -- --component "PR stack"
cargo run --features storybook --bin storybook -- --story "Two commits compared"
cargo run --features storybook --bin storybook -- --component "Pull requests" --story "Overview and changed files"
```

To review a set of changes, start Storybook with `--review`. Repeat `--component` in the order you want to visit the examples. Add `--story` after a component to choose a specific example. Repeat the same component to compare several states.

```sh
cargo run --features storybook --bin storybook -- --review \
  --component "PR stack" --story "Open dependencies" \
  --component "Pull requests" --story "Overview and changed files"
```

The review list appears above the full catalog. Click **Next** or **Previous** to step through the list, or click a row to jump to it. **Hide list** gives the catalog more room. Search, filter and open any story without losing your place. Click **Resume** to return to the current review item with your catalog filters intact.

Ctrl-click a folder (Cmd-click on macOS) to expand all its subfolders. Search by folder, component, story name or tag. Type `#` to complete a tag from the story badges with the arrow keys and Enter or Tab. Click a **#stack** badge in the catalog or preview to compare stack examples across folders. Click the **×** on a tag pill to remove that filter, or use the **×** beside the field to clear the whole search. Open **PR stack** for the diagram alone or **PR stack pages** for full-page examples. The command line accepts a group name or full path such as `Components/GitHub/PR stack`, ignoring capitalization. A component alone opens its first story. If several components share a story name, specify both flags. **Fit** follows the window width and **Fixed** lets you test a narrow sidebar.

Open **Mermaid sequences** to try the [sequence diagram examples](docs/mermaid-sequences.md) used in pull requests. Scroll sideways to inspect a wide diagram, or use the code and copy buttons to check its source.

In **Annotation diagrams**, open **Cache walkthrough** to read an explanation with a flowchart and sequence diagram. Each diagram has its own Mermaid source and copy buttons. In **Diff annotations**, compare **Annotated added line**, **Annotated deleted line** and **Both sides annotated**. Unified shows the After file and keeps both sides’ annotations. Select **Added line 43** on an annotation or review to highlight the After line in the current view. Select **Deleted line 43** to open Split and highlight the Before line. Switching views preserves drafts, replies and model choices. Collapse an annotation with the caret to keep the conversation and draft. Annotations open in reading mode. Click **Reply**, or click the explanation and press Tab to type. Try **Focused annotation** under **Code annotations** to start with the block highlighted. Escape closes the editor and keeps the draft. **Resume draft** opens it again. The model picker sits inside the follow-up field.

**Upstream comments** shows sample GitHub and GitLab threads. In **Pending GitHub review**, click a code line or reply to an existing GitHub thread, then choose **Add to review**. Open **Pending** to inspect, discard or submit pending comments together. Submissions stay local and reset when switching stories. Linked handles open external profile pages.

The stories live in `src/ui/stories/`. [docs/ui-components.md](docs/ui-components.md) explains how to add one.

## Releases and installers

GitHub Actions builds installers for macOS (Apple Silicon `.dmg`), Windows (x64 `.exe`), and Linux (x64 and ARM64 `.deb` and `.rpm`):

- **Pull request build**: Comment `/build-app` at the start of a comment on an open pull request (requires write access to the repository). On fork pull requests, pin the reviewed commit SHA with `/build-app <sha-prefix>` (at least 7 hex characters). The workflow builds installers for that exact commit and replies to the PR with direct artifact download links.
- **Branch build**: Run the **Build Installers** workflow from the Actions tab on any branch (or run `gh workflow run build-installers.yml --ref <branch>`).
- **Tagged release**: From `devenv shell` (or `./scripts/release.sh`), run `release 0.1.0` (add `--bump` to update `Cargo.toml` / `Cargo.lock` first, or `--dry-run` to preview). It checks git state, creates a GPG-signed annotated tag signed by the pinned release key (`A57616E62A499B512EDA662E0FC8D7008588874B`, `.github/keys/release-signing-key.asc`), verifies the signature locally with the same check as CI, pushes the tag, and optionally watches the GitHub Actions run. Once the release assets are uploaded, `sign-release 0.1.0` can detach-sign `SHA256SUMS.txt` and upload `SHA256SUMS.txt.asc`. The Release workflow can also be re-run manually for an existing signed tag via `workflow_dispatch`.

macOS `.dmg` bundles are ad-hoc signed and Windows `.exe` installers are unsigned, so macOS Gatekeeper or Windows SmartScreen may prompt before first launch.

## Shell command (`revw`)

After installing Reviewable, you can optionally install the `revw` shell command so you can launch the GUI directly from any terminal (similar to `code` or `cursor`):

```bash
revw                # open Reviewable in the current folder
revw /path/to/repo  # open Reviewable in another folder
revw --wait         # keep the terminal attached until the window closes
```

### Installing or uninstalling `revw`

- **From the app**: Choose **Project → Manage CLI** to open **Shell command (revw)**. Ctrl/Cmd-click or middle-click to open it in a new tab. Choose **Install 'revw'** (or **Uninstall 'revw'**).
- **From a terminal**: Run `reviewable --install-cli` (or `reviewable --uninstall-cli` / `reviewable --cli-status`). On macOS this is `/Applications/Reviewable.app/Contents/MacOS/reviewable --install-cli`.
- **Windows installer**: You can also enable the optional **Install optional 'revw' shell command** checkbox during setup.

Install locations:

- **macOS**: `/usr/local/bin/revw` (prompts for administrator authorization only if `/usr/local/bin` is not writable).
- **Linux**: `~/.local/bin/revw` (no root required; the CLI page shows the `PATH` export line if `~/.local/bin` is not yet on `PATH`).
- **Windows (CMD, PowerShell, Git Bash, and WSL)**: `%LOCALAPPDATA%\Reviewable\bin\revw.cmd` alongside a POSIX `revw` shim (or `{app}\bin` when selected in the installer) and adds that folder to `PATH`. Running `revw` from a **WSL** terminal converts the current Linux or `/mnt/...` directory with `wslpath -w` and opens the Windows Reviewable GUI directly on that folder (no separate install inside WSL required as long as WSL inherits Windows `PATH`). If you instead install the Linux `.deb`/`.rpm` package inside WSL2 (WSLg), use the Linux install path (`~/.local/bin/revw`).

Reviewable marks its launcher script and refuses to overwrite or remove an existing unmanaged `revw` binary on `PATH`.

## License

MIT. See [LICENSE](LICENSE). Third-party icon notices are in [assets/icons/seti/NOTICE](assets/icons/seti/NOTICE).
