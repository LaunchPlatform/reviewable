# Reviewable terminology review

Audit against `49c3b300`. The [glossary](../GLOSSARY.md) is for everyday use.
This report maps current names to candidates for a later refactor. The mappings cover
the most consequential collisions found in the desktop app, Git and GitHub code,
`reviewable-ai`, `reviewable-model`, tests, Storybook and product docs. They are
representative, not an inventory of every occurrence.

## Terminology decisions

1. **Rename Context to Inspection.** Use **tool dock** for the whole right region
   and **tool rail** for the icon strip. Use **Inspect** for the rail action and
   **Inspection** for the panel. “Context” also describes model input and diff lines.
2. **Name source versions Before and After.** Reserve base and head for Git inputs,
   left and right for geometry. A merge base can differ from the base tip. A single
   pane can present text from either version.
3. **Classify providers by how Reviewable connects.** Use **API provider**
   and **CLI provider**. Keep billing checks at provider boundaries. Keep the shared
   **AI models** page and model picker.
4. **Name writes by destination.** An inline draft, a local note, a pending GitHub
   comment and a published comment have different lifetimes and audiences. This
   distinction matters more than how similar their cards look.

## UI wording to change with the code

| Where | Current wording | Proposed wording |
| --- | --- | --- |
| [Zen map](../src/ui/nav/state.rs) | Split left - Original, Split right - Review | Split left · Before, Split right · After. Keep the short revision ID. |
| [Review threads](../src/ui/review/thread.rs) and [AI notes](../src/ui/context/annotations.rs) | Original line, Original, Reviewed | Before or After beside the line number. Use “Show line on the Before side in Split” for the action. |
| [Command panel](../src/ui/command_panel.rs), [console](../src/ui/context/console.rs), errors and [stories](../src/ui/stories/ai.rs) | Agent console | AI request console. It shows request diagnostics across chats. |
| [View menu](../src/ui/project_menu.rs) | Show context | Show tool panels. Use Inspect and AI on the rail. |

Use Before and After only for source versions. Keep “Reviewed with Reviewable”
for the optional review attribution, “Review” for the PR tab and “Current” for a
current selection. The [storage audit](stored-terminology.md) identifies labels
that are also parsed, saved or sent to another service.

## 1. Window layout and tool ownership

[The prototype description](design.md#prototype) calls the same region the right
toolbar, sidebar and Context. The [dock implementation](../src/ui/context/dock.rs)
already calls the buttons a rail and treats Context and AI as peers. The shared
`ui::context` module still owns inspection, chat, models, history and docking.

| Current name and source | Proposed name | Reason |
| --- | --- | --- |
| [layout](../src/ui/app/layout.rs) `ColumnRects`, `ColumnWidths`, `left / center / right` | `WorkspaceRects`, `WorkspaceWidths`, `sidebar / document / tool_dock` | Scope physical columns to the main window. |
| Same file, `ContextColumn`, `CONTEXT_MIN`, `CONTEXT_COLLAPSED` | `ToolDockMode`, `TOOL_DOCK_MIN`, `TOOL_RAIL_WIDTH` | AI alone uses the same layout. |
| [window state](../src/ui/mod.rs) `context_width`, `split_ratio`, `git_split_ratio` | `tool_dock_width`, `before_pane_width_share`, `sidebar_upper_height_share` | Three independent dimensions. Keep the existing `sidebar_width`. |
| [sidebar](../src/ui/sidebar.rs) `SidebarEvent::GitSplitRatio` | `SidebarEvent::SidebarUpperHeightShare` | The [PR list](../src/ui/pulls/view.rs) and Git tab share the changed-files divider. Check that dragging in either tab updates both. |
| [panel](../src/ui/context/panel.rs) `ContextUiState`, `dock_ratio`, `stack_ratio` | `ToolDockState`, `top_tool_height_share`, `after_inspection_height_share` | Separate the tool stack from the pair of inspections. Move the last field to inspection layout state when separating owners. |
| Same file, `ContextLayout::Vertical`, `ContextPane::{Before, Current}` | `InspectionLayout::SideBySide`, `InspectionSource::{Before, After, File}` | Current can also be a standalone file. Rename physical `ContextRegion` to `InspectionRegion`. |
| [dock](../src/ui/context/dock.rs) `Tool`, `Windows` | `DockTool`, `DetachedTools` | Includes detached Inspection and AI windows. AI tool calls are unrelated. |
| [app events](../src/ui/app/events.rs) `show_context`, [panel](../src/ui/context/panel.rs) `ContextEvent` | `show_tool_dock`, then separate `ToolDockEvent` and `InspectionEvent` | Route expand, stack and detach to the dock. Keep symbol jumps with inspection. |
| [View menu](../src/ui/project_menu.rs) `View::Context`, “Show context” | `View::ToolPanels`, “Show tool panels” | Alt+C controls the shared open state, including when AI is selected. |
| [quotes](../src/ui/context/quotes.rs) `Origin::ContextPanel` | `Origin::ToolPanel`, “Tool panel” | Position and window identity alone currently group both panels. Label a specific tool only when known. |

Map `Tool::Context` to `DockTool::Inspection`, `ContextPanes` to `InspectionPanes`
and `ContextTarget` to `InspectionTarget`. Separate the action label from the
panel title in `Tool::name` callers. Update the detached window, accessible names,
Storybook selectors and tests together. Keep AI, Call paths and References.
Avoid replacing `egui::Context`, diff context or model context.
For a later module move, start with `ui::tool_dock` for shared hosting,
move symbol inspection to `ui::inspection` and move conversations and model setup to
`ui::ai`. Moving the entire directory to any one of those names would recreate the collision.

## 2. Tabs, navigation and search

| Current name and source | Proposed name | Reason |
| --- | --- | --- |
| [sidebar](../src/ui/sidebar.rs) `SideTab`, [PR workspace](../src/ui/pulls/mod.rs) `Tab` | `SidebarTab`, `PrTab` | PRs opens a sidebar list. Review opens a section within one PR. |
| [history](../src/shell/history.rs) `TabStrip`, `TabHistory`, `ViewSnapshot` | Keep these names in their module | They already describe document navigation. A snapshot restores a visit, including PR-specific detail in `PullVisit`. |
| Same file, `InternalPage::Ai`, `InternalPage::Cli` | `AiModels`, `ShellCommand` | These pages configure models and the `revw` launcher respectively. |
| [window](../src/ui/mod.rs) `Center`, `Session` | `SourceDocument`, `RepositorySession` | The first holds a file, diff or neither. The second owns repository state across document changes. |
| [tool widgets](../src/ui/context/widgets.rs) `Tab`, `Sessions.selected`, `Sessions.active` | `ToolTab`, `selected_tool_tab`, `active_chat_index` | The selected tab can be References while an inline question goes to a chat. Preserve the remembered inspection separately. |
| [Zen state](../src/ui/nav/state.rs) `FileView::{Unified, SplitRight, SplitLeft}` | `ZenDiffView::{Unified, SplitAfter, SplitBefore}` | Encodes focus as well as layout. Keep `DiffMode::{Unified, Split}` for layout alone and the spatial UI labels for keyboard help. |
| [search widget](../src/ui/global_search.rs) and [worker host](../src/ui/app/project_search.rs) `GlobalSearchState`, `GlobalSearchCmd`, `GlobalSearchProps` | `ProjectSearchState`, `ProjectSearchCmd`, `ProjectSearchProps` | Searches one active tree. Keep Find, command panel and Zen search distinct. |

The [navigation design note](navigation.md) still describes an initial proposal.
Use [the current Zen state](../src/ui/nav/state.rs) and [free-form cursor](../src/ui/nav/free.rs)
for implemented levels and selection behavior. In particular, “view” can mean a tab
destination, a diff layout or a Zen focus choice.

## 3. Comparisons, coordinates and code intelligence

The strongest counterexample to a global rename is [PR snapshot conversion](../src/ui/pulls/snapshot.rs).
`Target.branch` receives `Pull.base`, while `Pull.branch` names the head branch.
The loader then resolves the actual Before tree. A single commit uses its first
parent or the empty tree. A PR pair requires a merge base. [Local Git comparisons](../src/git/mod.rs)
also support direct endpoint comparisons.

| Current name and source | Proposed name | Reason |
| --- | --- | --- |
| [PR metadata](../src/ui/pulls/mod.rs) `Pull.base / branch / head` | `base_branch / head_branch / head_oid` | Keep `base_oid`. A branch name and an object ID have distinct lifetimes. |
| [fetch](../src/git/review.rs) `Target.branch / base / head` | `PrFetchTarget.base_branch / base_oid / head_oid` | These are the requested inputs. |
| [PR revisions](../src/ui/pulls/mod.rs) `Revisions.base / head`, [history](../src/shell/history.rs) `DiffEndpoints.before / review` | `before_oid / after_oid` on both | These identify the resolved comparison. Keep separate storage and history types. |
| [snapshot](../src/ui/pulls/snapshot.rs) `Checkout`, [PR module](../src/ui/pulls/mod.rs) `Checkout` | `PrComparisonLoader`, `WorkingTreeSummary` | The loader fetches objects without changing the working tree. The other struct describes the local branch and file tree. |
| [PR source](../src/ui/pulls/context.rs) `Context`, [local source](../src/ui/app/revision.rs) `Sources` | `PrSourceIndexState`, `IndexRevisions` | These select and index source trees. Neither owns the Inspection panel. |
| [diff](../src/diff.rs) `DiffSide::{Left, Right}`, [review](../src/shell/review.rs) `LineOrigin::{Base, Review}`, [highlighting](../src/ui/text_view/mod.rs) `HighlightSide::{Old, New}` | Use `SourceSide::{Before, After}` where the value identifies source ownership | Check conversions at each boundary, especially unified deletions and renamed files. |
| [selection](../src/ui/mod.rs) `CodeSelection.side`, `LocHit.side` | `display_pane` with `CodePane::{Single, Left, Right}` | Today 0 can mean file, unified or split left. Derive the pane using layout as well as the number. |
| [parser](../src/diff.rs) `LineKind::Hunk`, `HunkMark.line` | `HunkHeader`, `anchor_line` | A header is metadata. The navigation anchor is a source line. Keep `unified_row` and `split_row` for scrolling. |
| [AI proposal](../src/ui/context/annotations.rs) `Proposal.column` | `start_scalar_offset` | This offset counts Unicode scalars. [Symbol segments](../reviewable-model/src/address.rs) record bytes. |

**Audit before changing numeric sides.** Compare [pointer input](../src/ui/text_view/input.rs)
with [the PR composer](../src/ui/text_view/patch/composer.rs). A PR draft on the After side can
carry 1 even in Unified and map to 0 at paint time. Separate source ownership from
display placement at the producer. Test a deleted line in Unified, a pure deletion in
Split, a renamed path and a switch of layout with an active draft.

## 4. AI providers, settings and conversations

The [model registry](../src/ui/context/models.rs) already has a useful distinction in
`ModelSelection::Api` and `ModelSelection::Cli`. Carry it through the rest of setup
and dispatch. One provider can expose many models.

| Current name and source | Proposed name | Reason |
| --- | --- | --- |
| [chooser](../src/ui/context/models/vendors.rs) `Vendor::{Api, Guided}` | `ProviderOption::{Api, Cli}` | “Guided” describes a setup flow. Both choices select a provider. Reserve `ProviderPreset` for configuration values, `ModelProvider` for the integration and `ProviderKind` for its connection mechanism. |
| [CLI setup](../src/ui/context/subscriptions.rs) `subscriptions::Subscriptions`, `Preferences` | `cli_providers::CliProviders`, `CliProviderPreferences` | Setup, discovery, sign-in and model selection belong to the connection. |
| [registry](../src/ui/context/models.rs) `Registry.items / connected`, `agent()`, `model_id()` | `ModelRegistry.api_models / connected_cli_models`, `is_cli_model()`, `resolve_registry_id()` | Distinguish a registry ID from the provider's model ID. |
| [dispatch](../src/ui/context/live.rs) `subscription`, [shutdown](../src/ui/context.rs) `finish_subscriptions` | `uses_cli`, `shutdown_cli_providers` | These choose a runtime path or stop connections. |
| [AI crate](../reviewable-ai/src/lib.rs) `Agent`, `Choice`, `Session`, `subscription()`, `Subscription` | `CliProvider`, `CliModelChoice`, `CliSession`, `cli_backend()`, `CliBackend` | Distinguish the CLI adapter from the authenticated [connection](../reviewable-ai/src/connection.rs) and local chat. Keep `Billing::Subscription` and the verification gate. |
| [chat](../src/ui/context.rs) `Book`, `Message`, `Message.thread` | `ChatAndNoteState`, `ChatTurn`, `note_key` | A turn contains question, answer and status. The optional key links a local note, independent of GitHub and CLI threads. |
| [history](../src/ui/context/history.rs) `History`, [preferences](../src/ui/context/history/preferences.rs) `Preferences` | `ChatAndNoteStore`, `ModelPreferencesStore` | History and per-user model settings have separate files and locking rules. |

**Separate types in a later change.** [Target](../reviewable-ai/src/models.rs) describes
an API configuration, but `Registry::register` also constructs one for a connected CLI model.

| Field | API configuration | Connected CLI model |
| --- | --- | --- |
| `root` | API root for compatible endpoints | Provider name used in saved selections |
| `id` | Persistent configuration ID | Window-local registration ID |
| `model` | Provider model ID | Provider model ID |

Split the records into `ApiModelConfig` and `ConnectedCliModel` behind a shared picker.
Preserve identity across reconnects. Never retry against a different model just because
a numeric ID was reused. Keep provider-wide CLI permissions separate from per-model API permissions.

## 5. Drafts and publication

| Current name and source | Proposed name | Reason |
| --- | --- | --- |
| [composer](../src/shell/review.rs) `ReviewDraft`, `ComposerMode::{Ask, Review}` | `InlineDraft`, `AskAi / ReviewComment` | The same unsent text can change modes. |
| [local drafts](../src/ui/app/local_reviews.rs) `LocalReviews` | `LocalInlineDrafts` | Parks in-memory drafts by comparison and path. |
| [PR composer](../src/ui/text_view/patch/composer.rs) `Book` | `PrThreadState` | Holds threads, comments and parked drafts, independent of the chat book. |
| [PR access prompt](../src/ui/pulls/mod.rs) `State.pending_review`, `start_pending_review()` | `request_awaiting_trust`, `start_approved_request()` | The app holds a request while the user decides whether to grant access. A pending GitHub review comes from the `PENDING` query in [reviews](../src/ui/pulls/reviews.rs). |
| [review state](../src/ui/pulls/reviews.rs) `Review`, [subject](../src/shell/review.rs) `ReviewSubject` | `PrReviewState`, `CommentSubject` | Separate a review and verdict from the location of a comment. |
| [delivery](../src/shell/review.rs) `Delivery::Queue / Publish` | `AddToPendingReview / PublishNow` | Both request GitHub writes. Queue can sound like local background work. |
| Same file, `ReviewComment.reply_to`, `thread_id` | `root_comment_index`, `github_thread_id` | A local vector index and a remote identity must never be substituted. |

## Implementation sequence

1. Update wording in the [README](../README.md) (Explain with AI, Alt+C),
   [agent notes](../AGENTS.md) (three columns and Context), [design](design.md)
   and [component catalog](ui-components.md) (sidebar tabs, chat stories).
   Keep historical notes identifiable as proposals. Check labels, accessibility text,
   Storybook names and screenshots together.
2. Rename private layout fields and events in small groups. Exercise resizing,
   detaching both tools, restoring a stack and switching inspection tabs while an
   inline question targets the active chat. The [dock tests](../src/ui/context/dock.rs)
   already cover reorder and comparison independence.
3. Migrate source and pane types separately from the draft and GitHub write paths.
   Check [comment ranges](../src/ui/pulls/ranges.rs) against GitHub patch hunks, including a selection across two navigation hunks.
   Verify Back and Forward across a PR range, both diff layouts, and a working-tree file.
   Exercise pending and immediate delivery against fixtures.
4. Rename the provider APIs and their callers together. Drop obsolete names and
   compatibility wrappers. Change the storage readers, writers and fixtures in the
   same release. Follow the [storage audit](stored-terminology.md) for the reset
   policy, exact fields, external formats and verification plan.
