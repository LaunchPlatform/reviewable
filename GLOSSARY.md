# Reviewable glossary

Shared vocabulary for issues, agent prompts, design discussions and code review.
Use the terms in bold to describe the part of the app you want to change.
See the [implementation map](docs/terminology-review.md) for code locations and [stored formats](docs/stored-terminology.md) for settings, exports and external formats.

[Window and tools](#window-and-tools) · [Sources and diffs](#sources-and-diffs) · [Navigation and search](#navigation-and-search) · [AI and models](#ai-panel-and-model-settings) · [Annotations and reviews](#annotations-and-github-reviews)

## Quick translation

| If you mean… | Say… |
| --- | --- |
| “The right column is too wide” | “Narrow the **tool dock**” or “narrow the **After diff pane**.” |
| “Move AI above the symbol results” | “Stack the **AI panel** above the **Inspection panel** in the **tool dock**.” |
| “Add a button to the right toolbar” | “Add a button to the **tool rail**.” For a control on one panel, name its **panel title bar**. |
| “Change the context” | Specify **symbol inspection**, **diff context lines** or **model input**. |
| “Use Codex CLI” | “Add a **CLI provider**” for a new integration, or “enable a **model** from the existing CLI provider.” |
| “Save my comment” | Specify **keep the inline draft**, **add to pending GitHub review** or **publish now**. Only the first stays on this machine. |
| “Go back in history” | Specify **tab history**, **commit history** or **chat history**. |

## Window and tools

![The navigation sidebar lists commits and files. The document area shows Before and After diff panes. The tool dock stacks Inspection above AI beside the tool rail.](docs/window-layout.svg)

Drag the **diff divider** to resize Before and After. Drag the **dock boundary**
to resize the entire tool dock. The **tool divider** between Inspection and AI
adjusts their heights. You can also swap the two panels.

You can see the workspace before opening a repository. Once a repository is open,
detaching the AI panel gives you a second window. Both windows share one
repository session, and the files in your [working tree](#sources-and-diffs) stay unchanged.

| Term | Meaning |
| --- | --- |
| **Window** | A native window managed by the operating system. The main window hosts the workspace. A detached tool window hosts one panel. |
| **Workspace** | The review area inside the main window. It includes the **navigation sidebar**, **document area** and **tool dock**. |
| **Repository session** | The state Reviewable keeps in memory for an open repository, including its branches, selected comparison and symbol indexes. |
| **Navigation sidebar** | Left region. Its **sidebar tabs** are PRs, Git, Files and Search. The **changed-files divider** separates the PR list or commit list from the changed files below. PRs and Git share its position. |
| **Document area** | Main destination for files, diffs and pages. A **document tab** in the top strip owns a navigation history. The **document toolbar** includes Back and Forward beside the path on source views. |
| **Tool dock** | Right region including the rail and any docked panels. Drag the **dock boundary** to change its width. Collapsing the dock leaves the rail available. |
| **Tool rail** | Vertical strip of Inspect and AI buttons. A button can focus a detached tool window. |
| **Tool panel** | Either **Inspection** for local symbol inspection or **AI** for conversations. A **tool stack** shows both panels. Its **tool divider** changes their relative heights. |
| **Expand / restore** | Give one panel the main area or return to the previous layout. **Detach / dock** moves a panel into its own native window or back. Closing that window docks the tool again. |
| **Code viewport** | Visible portion of the source. The **gutter** holds line numbers. The **minimap** shows an overview with a viewport indicator. The **symbol hover toolbar** offers actions for a name. The **hunk toolbar** acts on a change. |

### Inspection panel

Choose **Inspect** on the tool rail to open **Inspection**.
Its tooltip says “Inspect symbol references and call paths”.
An **inspection** is the result of looking up a symbol on one source side.
The **inspection tabs** are **Call paths** and **References**. They retain separate results
and share the **Show tests** filter. Opening another inspection on one side preserves the other side.

| When both results exist | Before inspection pane | After inspection pane |
| --- | --- | --- |
| Stacked inside Inspection | Lower | Upper |
| Side by side in expanded Inspection | Left | Right |

The **inspection divider** adjusts the heights of the Before and After panes.
The **tool divider** above or below Inspection adjusts the space shared with AI.
Use **Before** and **After** as pane labels.
A standalone file uses the current file's inspection without a second revision.

- A **symbol** is a particular declaration or binding. A **definition** is its declaring location. A **reference** is a use resolved to it. Matching text alone can identify several candidates.
- **Call path to here** traces callers toward a target symbol. A **call edge** connects caller and callee. A **call site** is a particular occurrence. The graph distinguishes a direct call from passing a function as a value. A **route** is one path through the map.
- The **symbol index** belongs to a source tree. A **language service** can enrich syntax results on an eligible trusted checkout. Local inspection does not send a model request. **Explain with AI** does.

## Sources and diffs

| Term | Meaning |
| --- | --- |
| **Repository / working tree** | A Git repository stores objects and refs. Its working tree contains files on disk. Selecting a **review branch** changes the comparison while the **checked-out branch** stays put. |
| **Comparison** | Two resolved source trees. The **base branch** and **head branch** are inputs. In a three-dot comparison the **merge base** is the common ancestor used as the Before endpoint. |
| **Before side / After side** | The starting and ending versions in the chosen comparison. These labels describe direction, regardless of commit dates or review progress. Before can mean a merge base, explicit starting revision, parent or empty tree. After means the selected endpoint, even when it differs from the PR head or local HEAD. |
| **PR snapshot** | Locally available Git data pinned to a PR revision. Files, Search and the command panel can use the PR head, selected commit or range head. Choose **Working tree** for local files. |
| **File view / diff view** | One source file versus a comparison of versions. A **changed file** belongs to the comparison. A file reached via a definition jump can have an unchanged diff. |
| **Unified / Split** | Diff layouts. Unified shows the file on the After side with deletion markers that open a deleted-lines popup. Split aligns the Before diff pane on the left with the After diff pane on the right. The **diff divider** changes their widths. |
| **Source side** | The version of the file a line comes from in a comparison, either **Before** or **After**. |
| **Display pane** | An area on screen that shows code. Split has two panes. Unified has one main pane. |
| **Navigation hunk / patch hunk** | A navigation hunk groups adjacent edits. A patch hunk starts with an `@@` header and can contain multiple edit groups separated by unchanged **context lines**. |
| **Source line / display row** | A source line is numbered from 1 on a particular side and path. A display row is indexed from 0 in a layout. An alignment gap can occupy a row without a source line. |
| **Text column** | A position within a source line. Specify the unit in code. Zen tracks grapheme clusters, inline excerpts use half-open Unicode scalar offsets, and symbol addresses use byte offsets. |

For a rename from `old.rs` to `new.rs`, say “open line 12 on the Before side in
`old.rs`” even if the document tab displays `new.rs`. Include the comparison
when the same file appears in several tabs.

### Where does each line appear?

In the [window illustration](#window-and-tools), the retry limit changes from 3 to 5.

```diff
- let limit = 3;
+ let limit = 5;
```

| Code | Source side | Split | Unified |
| --- | --- | --- | --- |
| `let limit = 3;` | Before | Left pane | Deleted-lines popup (click the deletion marker) |
| `let limit = 5;` | After | Right pane | Main pane |

Switching layouts changes where you see each line. The line with `3` still
comes from **Before**, even when you open it in the Unified popup.

## Navigation and search

- A **visit** records a destination in a document tab's **tab history**. Back and Forward restore visits. **Commit history** lists Git commits. **Chat history** reopens conversations and their drafts.
- An **internal page** has an app route such as `reviewable://settings/ai-models` for **AI models**. A **source address** identifies a commit or working-tree file and optionally a line, range or symbol. A **view snapshot** holds additional restoration state such as the diff layout.
- The **PR workspace** is a pull request’s view in the [document area](#window-and-tools). Its **PR tabs** are Overview, Commits and Review. A **PR diff** is a separate file destination within the PR workspace.
- **Find** searches loaded text in the focused pane. **Project search** scans the active file tree. The **command panel** opens files, diffs or commands. **Zen search** filters the active navigation list, such as branches, PRs or hunks.
- The **folder picker** is the Open project window for browsing folders and choosing a repository.
- A **background job** is work that runs off the UI thread and reports back to the part of the app that started it. Starting a newer job for the same purpose, or cancelling, discards the older job's result.
- **Zen mode** enables keyboard navigation and the **navigation map**. A **level** sets what you move through, such as hunks or lines. At hunk level, **Split left** and **Split right** select focus within Split. At line level, **Lines** and **Free-form** control cursor movement and selection. **Fullscreen** changes the window display independently of panel expansion.

## AI panel and model settings

| Term | Meaning |
| --- | --- |
| **Chat / chat tab** | A local conversation and its visible tab in AI. The **active chat** receives inline questions. Selecting References can leave the same chat active. |
| **Chat turn** | One question with its status, answer and associated activity. A **request** is an attempt to get a response. A CLI can start a fresh provider session while Reviewable retains the conversation. |
| **Turn reference / reply target** | A turn reference identifies a chat turn in model input. The reply target is the earlier turn whose answer the new question follows. An inline reply links turns on the same local note within one chat and repository. |
| **Quote / model input** | A quote attaches selected text and a source label to a draft. **Add to chat** stages it. **Explain** sends it. Model input may also include surrounding code and earlier turns within the model's **context window** (token budget). |
| **Model provider** | An integration that makes AI models available (`ModelProvider`). An **API provider** uses a configured endpoint or Bedrock. A **CLI provider** uses an approved executable such as Codex CLI or Grok Build. |
| **Provider kind** | How Reviewable connects. `ProviderKind` is either `Api` or `Cli`. |
| **Provider option** | An entry in the **Add model** chooser, either `ProviderOption::Api` or `ProviderOption::Cli`. |
| **Provider preset** | Predefined configuration values for a known provider (`ProviderPreset`). |
| **Model / model selection** | A model has a provider-specific ID and can have a display name. A saved selection identifies an API configuration or a CLI provider and model pair. **AI models** is the settings page for both kinds. |
| **CLI connection / model catalog** | A connection gives the window access to the signed-in provider. Its catalog lists available models. Selected models are saved preferences. A selected model must be available on the live connection to be usable. |
| **Registered CLI model** | A selected model with a window-local ID in the model picker (`RegisteredCliModel`). A remembered Codex sign-in lets Reviewable register it offline. The CLI connection verifies availability before a request sends code. |
| **Reasoning effort** | A model’s supported levels and default come from its model catalog. The picker can show the last verified values offline. A manual choice applies only in the current window. |
| **Default / last selected model** | A pinned API default takes precedence for new chats. Otherwise the picker follows the last choice. An existing draft can carry its own choice. |
| **AI tool / tool permission** | An extra lookup such as reading review files or fetching a public URL. Permissions apply per API configuration or CLI provider. Turning lookups off still allows the question and attachments to be sent. |
| **AI request console** | Shows request diagnostics. Its export includes API and CLI chat requests and raw API requests captured in this window. It does not read saved chats. |
| **Shell command** | `revw` launches Reviewable. Its installation is separate from CLI provider setup. |

## Annotations and GitHub reviews

**Annotation** is the shared inline presentation. Name the destination before describing a write.

| Term | Ownership and effect |
| --- | --- |
| **Inline composer / inline draft** | The editor and its unsent text. **Ask AI** and **Review comment** can share the same draft. The active mode determines where submission goes. |
| **AI annotation / local note** | An AI annotation links a conversation to source. A local note records the anchor, draft and any saved revisions. A proposed note is a suggestion tied to quoted text. Dismissing an annotation can leave it in local history. |
| **Review comment / thread / reply** | A GitHub review comment starts a discussion on lines or a file. Replies belong to the root thread. **Resolved** describes discussion state. **Outdated** describes the location relative to newer code. |
| **GitHub patch hunk / file comment** | A new line thread must fit within one patch hunk on the selected side, which can include several navigation hunks. With the default settings, a selection outside that range can become a file comment that Reviewable displays inline. |
| **PR discussion** | General comments on the pull request, separate from line and file review threads. |
| **Pending GitHub review** | **Add to review** sends a private comment or reply to GitHub. It has left the local editor. **Submit review** publishes the pending GitHub review with a verdict such as Approve. |
| **Immediate comment** | **Comment now** or **Reply now** publishes directly when allowed. A pending GitHub review must be submitted first. A **draft PR** describes the PR's readiness, independent of these comment states. |

The **PR access prompt** holds a request locally while you decide whether to review once, trust the author for this repository or go back.
Approving access lets the request proceed. It does not give the PR an Approve verdict.

**Project trust** governs local language analysis. **PR author trust** governs reuse of review
objects and caches for that author and repository. **Review once** uses temporary Git storage.
Neither decision signs in to a model provider or grants AI tool permissions.

**Allow once** in the **symbol hover toolbar** authorizes one Cargo dependency
download for the active revision. It does not change project trust or PR author
trust. The **Cargo workspace** is the set of Rust packages Cargo manages together.
See [Rust type hover](docs/language-setup.md#rust-type-hover).

For behavior and setup, see [the user guide](docs/review.md), [GitHub](docs/github.md),
[Ask AI](docs/ask-ai.md), [CLI providers](docs/cli-providers.md) and
[language services](docs/language-services.md).
