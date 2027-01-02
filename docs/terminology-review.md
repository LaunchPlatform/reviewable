# Reviewable terminology and implementation map

Use the [glossary](../GLOSSARY.md) when describing a feature. This map replaces the proposal in #399. The [format reference](stored-terminology.md) covers storage, resets and integration boundaries.

## Window and navigation

| Responsibility | Implementation |
| --- | --- |
| Navigation sidebar, document area and tool dock | [Workspace geometry](../src/ui/app/layout.rs) computes `WorkspaceWidths` and `WorkspaceRects`. `sidebar_upper_height_share` is common to PRs and Git. `before_pane_width_share` controls Split. |
| Document navigation | [RepositorySession and SourceDocument](../src/ui/mod.rs) hold checkout and document state. [TabStrip, TabHistory and ViewSnapshot](../src/shell/history.rs) restore visits. [SidebarTab](../src/ui/sidebar.rs) and [PrTab](../src/ui/pulls/mod.rs) switch other regions. |
| Search | [Project search](../src/ui/project_search.rs) works with a [background host](../src/ui/app/project_search.rs). Find operates on loaded text. Zen search filters the current list. |
| Folder picker | [`FolderPicker`](../src/ui/app/picker/host.rs) owns the open picker and its background listing. [The window](../src/ui/folder_picker.rs) paints it. [The job runner](../src/ui/worker.rs) runs background jobs. |
| Docking | [DockTool, ToolDockState, DetachedTools and ToolDockEvent](../src/ui/tool_dock.rs) coordinate the rail, stacking and native windows. `top_tool_height_share` controls the tool divider. |
| Inspection | [InspectionSource, InspectionRegion and InspectionLayoutState](../src/ui/inspection.rs) distinguish version, placement and inspection divider. The panel emits `InspectionEvent` for jumps and changes to the Before and After panes. [App events](../src/ui/app/events.rs) route actions to the host. |
| AI panel | [AI state](../src/ui/ai.rs) owns conversations and local notes. [ToolTabs](../src/ui/ai/widgets.rs) retains the active chat even while an inspection tab is selected. |

## Source and comparison boundaries

- [PrFetchTarget](../src/git/review.rs) carries the requested base branch, base OID and head OID. [PrComparisonLoader](../src/ui/pulls/snapshot.rs) resolves the endpoints. A three-dot comparison starts at the merge base. A single commit starts at its first parent or the empty tree.
- [SourceSide](../src/diff.rs) records Before or After. [CodePane](../src/ui/mod.rs) identifies a single display pane or the left or right pane of Split. Unified deleted lines still belong to Before. Use the Before path for a renamed file.
- [PrSourceIndexState](../src/ui/pulls/source_index.rs) and [IndexRevisions](../src/ui/app/revision.rs) select source trees. The language service and [reviewable-model](../reviewable-model/src/address.rs) work with source addresses. A symbol byte offset, a Unicode scalar offset in a quote and a grapheme position in Zen are different units.

## Models, conversations and reviews

- [ProviderOption](../src/ui/ai/models/provider_options.rs) identifies an Add model entry. [ModelProvider, ProviderKind and ProviderPreset](../src/ui/ai/models.rs) describe the integration, mechanism and defaults. Only [ApiModelConfig](../reviewable-ai/src/models.rs) has an API root and protocol. A registered CLI model has a window-local ID. The [CLI provider](../src/ui/ai/cli_providers.rs) can register a remembered selection before opening a live connection.
- [ChatAndNoteState](../src/ui/ai.rs) links a chat turn to a local note by key. [InlineDraft](../src/shell/inline.rs) holds unsent text across composer modes. [PrThreadState](../src/ui/text_view/patch/composer.rs) holds the PR discussions and parked drafts.
- [PR access](../src/ui/pulls/mod.rs) waits for trust locally. [PrReviewState](../src/ui/pulls/reviews.rs) handles a private pending GitHub review and its verdict. Both adding to that review and publishing immediately write to GitHub.

## Intentional exceptions in the terminology audit

| Remaining wording | Reason |
| --- | --- |
| Context, session, history, column | `egui::Context`, diff context lines, model context windows, CLI sessions, Git history, tab history and text columns have their own meanings. |
| Review, reviewed, draft | PR review, review branch, draft PR and the optional “Reviewed with Reviewable” attribution describe actual review workflows. |
| Old and new, left and right | Git patch fields, gitoxide data, GitHub line sides and physical layout. The cached Git change record still uses `old_path`. |
| Agent and subscription | Agent Client Protocol, CLI commands, account eligibility and external billing fields. Agent instructions address development tools. Mermaid agent examples describe unrelated systems. |
| Target and source | Language-server targets, type definitions, navigation targets, source text and Rust source locations. |
| Legacy filenames and markers | Reset and negative parser tests, historical audits, benchmark reports and Git history. Language fixtures include ordinary class names such as `Context` and filenames such as `settings.json`. |

See [UI components](ui-components.md) for Storybook review instructions.
