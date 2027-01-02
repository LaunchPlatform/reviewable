# Using Ask AI

[Model setup](#set-up-a-model) · [CLI providers](#cli-providers) · [Questions](#ask-a-question) · [Notes](#inline-notes) · [Troubleshooting](#inspect-requests)

## What the model receives

**Each follow-up shares completed turns from this chat and repository with the selected model**, even when you switch providers. This can include earlier source excerpts. Start a new chat with **+** to keep a question separate. Older turns drop out as the model's context fills. Hidden reasoning, tool logs and chats saved before this feature stay local.

Direct chat starts with the question. A model can request more context according to its tool permissions. Inline questions include the displayed lines. For a whole diff, Ask AI sends the path, added and removed lines, and nearby context. Tools and annotations use the After file, or the Before file for a deletion. This can share removed text with the provider. To ask about specific removed lines, select them on the Before side. If the source is missing or no longer matches, Ask AI omits the new source and labels it **Question only**. The model can ask you for more context.

Ask AI splits larger reviews into [context-sized parts](ask-ai.md#large-reviews). Each send covers up to eight parts. Choose **Continue AI review** for the next group. The 64 KiB limit still applies to raw input and individual questions.

Gateways and loopback servers can forward code, and requests can incur charges even when cancelled. History stores questions and answers locally in plaintext. Removing a model does not revoke its key at the provider. For failed or cancelled requests, **Retry** resends the question to the original model using the current matching source. Revising a note requires its original selection to still match.

**Tool permissions** are under each connected CLI provider and in each API
model editor. Set **Review files and diff** and **Public web** separately.
New configurations open with both set to **Allow**. The model can read
review files and fetch public URLs without asking. URLs can contain private
data. Choose **Ask each time** to review requests or **Off** to disable a lookup.
These settings apply to additional [lookups](ask-ai.md#review-tools).
Submitting still shares the question and its attachments.

## Set up a model

Open **Project → AI models…** or search for **AI models** in the command panel.

Use **Add model** to choose a provider. For an API provider, check the endpoint,
enter your key if required, choose a model and select **Save model**. Codex
and Grok guide you through sign-in. Each CLI provider has one **Edit** action for all of its models.
Use **Edit** or **Remove** on individual API models. The **More**
menu on API models includes duplication, reordering and disabling.

Add a preset or enter a Chat Completions API root, for example `http://127.0.0.1:11434/v1` for Ollama. Enter an installed model ID or use **Test and list models**. Hosted presets link to provider key pages. Choose session-only storage if the OS keyring is unavailable. Duplicate a saved model to reuse its connection.

For OpenRouter, select its preset and choose **Connect with OpenRouter**. Authorize in the system browser, return and save the model. This creates a user-owned key billed to your OpenRouter credits. If a local callback is unavailable, enter a key manually. Revoke unused keys in your OpenRouter account.

Build with `cargo run --features bedrock -- /path/to/repo` to enable **Bedrock**. Choose a direct AWS profile, region and Converse-compatible model ID or inference profile ARN. For IAM Identity Center, run `aws sso login --profile NAME` first. Grant `bedrock:InvokeModel` or, for streaming, `bedrock:InvokeModelWithResponseStream`. Reviewable does not import AWS secrets.

Reviewable remembers your last model choice across projects and restarts. A CLI model becomes available after its provider reconnects. To pin an API model for new chats, choose **Default** in **AI models**. Choose **Use last selected model** to follow the picker again.

See the [provider research and implementation plan](ask-ai.md) for proposed local and hosted model support.

## CLI providers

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
requirements and billing restrictions in [CLI provider support](cli-providers.md).
The adapters have only been tested offline. Try a synthetic question before sharing code.

## Ask a question

A green dot marks the conversation that receives inline questions. Select **+** to start another chat, or use **History** to reopen a conversation with its draft.

Use **Ask AI** in the toolbar for a whole file. For a line or range, click or drag the line numbers and choose **Ask AI**. In Unified, open a deletion marker and right-click the deleted text to ask about the Before lines. Switching between **Ask AI** and **Review comment** keeps the same inline draft. In **Ask AI** and the AI panel, press **Enter** to send or **Shift+Enter** to insert a line break. **Send** and **Ctrl/Cmd+Enter** also send immediately. Select a configured model before sending.

Select text in code, a pull request, or a Markdown preview and right-click. Choose **Explain** to send the selection and its source to the current model. Choose **Add to chat** to attach a read-only quote to your draft. You can add more quotes, remove one with **×**, and type your question below them. Submit sends the question, the quoted text and the source labels. Click a linked source in the conversation to return to it. Retry uses the saved quotes when you move between views in the same repository. A dependency source link works only during the session that opened it.

If the model includes a separate thinking block in its answer, expand **Thinking** to read it.

When a code name shows a navigation or type toolbar, choose **Explain with AI** to ask the current chat model for a short explanation in simple English. A click sends the name and nearby lines from that side of the file. When available, it includes up to 80 lines of the definition in the same file. Hovering alone sends nothing. The answer appears in the AI panel and stays linked to the name.

Ask a follow-up while a reply is in progress. Questions wait in order above the chat input. Hover over a queued question to edit or cancel it. Editing pauses that question and those behind it until you save or discard the edit. Wait for queued questions or cancel them before closing the tab. Closing the app cancels unfinished work. The first question and pull request title give each tab a short local name. Right-click a tab to rename it.

Click a PR or reviewed file reference to jump there in Reviewable. Right-click
and choose **Open in browser** to visit GitHub. **Copy Markdown** keeps the GitHub URLs.
In chat, choose **Expand** to read an annotation alongside its tool history.
The annotation in the code view shows progress only while the request is running.

## Inline notes

Send just `?` to a configured model for a plain-language explanation of selected code or documentation. To request an inline note, select the expression, choose **Ask AI** with a configured model and ask “Annotate this expression and explain what happens if it fails.” You can also request several notes on a range or a Mermaid diagram. Review the quoted text, line and column, then choose **Show inline** to keep an individual note on the Before or After side. Notes stay local. Reopen the same source to restore a dismissed note. If a quote occurs more than once, try a smaller selection.

To revise a local note, open its reply editor, select a configured model and check **Revise this note**. Ask for a change, for example “Explain why the second call returns nothing.” The request includes the current note and its selected code with surrounding context. Choose **Replace note** to accept the wording on the same code. Open **Version history** and choose **Restore** to bring back any earlier version. Restoring also saves the version you just replaced.

**Reply** on an AI annotation links your question to the last completed answer on that local note in the active chat and repository. If the answer has fallen outside the context window, Reviewable tries to include a short excerpt. The model must ask each time it wants to [look up older turns](ask-ai.md#chat-turns-and-replies), even with **Review files and diff** set to **Allow**. This can share earlier questions and answers with the selected provider. Choose **Off** to disable these lookups. Recent chat history and reply excerpts still accompany questions.

Submitting replaces the editor with the pending answer. If you also typed a review comment, reselect the same range on the same side to resume it. The minimap shows AI annotations in violet and review comments in amber.

Inline AI notes and review comments align their text with the code and place a slim accent in the gutter. They wrap within 800 points on wide screens. To extend them to the right edge, turn on **Use the full width for inline annotations** under **Settings → Code**.

Click an underlined model to return to its chat turn. Click a source location in chat to find the code. Dismissing an AI annotation leaves the turn in chat history. **Restore in code** becomes available when the matching source is open.

## Inspect requests

Reviews with an API provider require [native tool calling](ask-ai.md#review-tools). Choose a model that supports Chat Completions function calling or Amazon Bedrock Converse tools. Each review part can make up to four non-streaming tool requests. Tools can read and search the attached selection, propose notes or revisions, and render diagrams. Expand a **Tool** row in **AI request console** for arguments and results. Copied logs and request exports include tool names and statuses. Arguments and results stay in the recent view, though the dialogue itself can contain the same code.

Click **AI request console** in the status bar or choose it from Ctrl/Cmd+Shift+P. Drag the top edge to resize the bottom panel while keeping your review open. Inspect the last 16 API and CLI requests in this window. Expand **Dialogue** for system instructions, user text and assistant output, **Request JSON** for the body (logical Converse input on Bedrock), or **Event log** for timing and failures. Copy includes the full text. Traces may include private code. **Clear finished** removes completed traces, including failed and cancelled attempts. Closing the panel keeps the draft and traces in memory and lets active requests continue. Narrow windows switch between **Requests** and **Raw request**.

Use **Copy logs** on a request to paste a troubleshooting prompt into an agent. Choose **This request** or, for Ask AI, copy the recent requests from the same chat in chronological order. These reports include protocol, local model number, streaming mode, byte counts, timings, status and errors. They omit dialogue, configured names, provider model IDs, endpoints and request bodies. Protocols and errors can still identify the provider. **This request with dialogue** adds the full system message, user message and available answer, including partial output. Check for private code and prior chat before sharing. Copying only writes to the clipboard.

Choose **Export requests** to include every API and CLI request made in this window, across all Ask AI chats and raw requests, in start order. The list shows up to 16 recent requests. Older requests and their dialogue stay in memory for export until **Clear finished** or window close. Clearing keeps pending requests. Saved chats from earlier windows are outside the export.

**Copy all requests** puts a troubleshooting prompt and JSON on the clipboard. Wait for **Requests copied** before switching apps or starting another action, which cancels a pending copy. **Save requests as JSON** writes a new `reviewable-ai-requests-*.json` file in Downloads (or your home folder if unavailable) and shows its path. Choose **Diagnostics only** to omit message content. **Include full dialogue** adds system instructions, submitted prompts and available model output, including partial replies. Review for private code before sharing.

In **Raw request**, choose a saved API model and enter the exact user message. Leave System empty to omit it or choose **Load review prompt** and edit it. **Send raw request** sends immediately with the saved model options. No source or history is attached, no actions run, and the exchange stays out of saved chats. Use **Reset draft** to clear the inputs.

## Local settings and history

**AI models** are shared across projects for your user account. Reviewable
stores provider settings, display names, CLI model choices and permissions in
`model-registry.json` in its local user data directory. Each window loads these
settings at startup. The last model choice lives in `last-model-selection.json`.
Earlier registry, selection and chat files remain untouched. Set up models
again after this format change. Remembered Codex sign-ins and executable
approvals are independent and can survive a registry reset.

Reviewable stores chats, notes, source locations and inline answers in
`chat-and-notes.json` in its local application data directory. A new build starts
with empty chat and note history when only older files are present. It leaves
those files untouched. This file is plain text. Avoid entering secrets. Only one
running instance can save chat and note history at a time. A second instance keeps
chats and notes in memory until it exits.
