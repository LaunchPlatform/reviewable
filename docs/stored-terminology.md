# Stored names and external formats

Storage decisions for the [terminology refactor](terminology-review.md).
The audit follows readers and writers at `49c3b300`. It covers the formats in the
repository without inspecting anyone's private files. **No data changes in this PR.**

## Clean break

Start fresh for changed app-owned formats. Use one reader and writer for each new
format. Remove old aliases, fallback paths and migration tests. Leave old files,
credentials, exports and posted comments untouched. There is no need to delete them
to stop reading them. Use stable provider IDs independently of chooser labels or presets.

The largest effects are losing access in the new build to old local chats, notes,
drafts and model preferences, and losing inline placement for older GitHub file
comments. A user who wants to keep a local record should copy it before switching
builds. The AI request console exports requests captured in the current window, including CLI chats. It does not back up saved chats.

## Where the names live

The roots below refer to the platform directories returned by
`ProjectDirs::from("io.amendable", "Amendable", "reviewable")`.
Use the directory functions in the linked sources to locate them on each OS.
For this terminology pass, keep the organization namespace. Changing it would
also move unrelated project trust and cache data on some platforms.

| Root and current file | Proposed file | Effect on first launch |
| --- | --- | --- |
| Config [settings.json](../src/settings.rs) | `user-settings.json` | Start with defaults, including empty recent projects, trusted PR authors and repository image grants. Update the temporary and backup paths derived from the filename. |
| Local data [context-v3.json](../src/ui/context/history.rs) and `context-v3.lock` | `chat-and-notes.json` and `chat-and-notes.lock` | Start with no chats or notes. This file holds AI state even though its name suggests symbol inspection. The v1 and v2 names in history tests are already obsolete. |
| Local data [ai-models.json](../src/ui/context/history/preferences.rs) and `ai-models.lock` | `model-registry.json` and `model-registry.lock` | Configure API models and CLI model choices again. Keep the short-lived registry lock. The last choice is written separately by atomic replacement. |
| Local data [ai-selection.json](../src/ui/context/history/preferences.rs) | `last-model-selection.json` | Start with no last choice. A saved selection and the default for new chats are separate. |
| Local data [cli-approvals/](../reviewable-ai/src/installation/preferences.rs) | Keep `codex.json`, `grok.json` and the directory lock here | These records bind executable approval to provider, entry, target and identity. A remembered login can reconnect even after model preferences reset. |
| Data [trust/](../src/analysis.rs) | Keep per-root files and `trusted` / `syntax` values | Local project trust is independent of PR author trust. Resetting settings does not revoke project trust. |

Use new filenames for incompatible JSON so stale content cannot prevent startup
or partially restore preferences through Serde defaults. Keep the history writer's
window lock separate from the model preference lock. A missing file starts fresh.
A corrupt file at the **new** path still needs an error.

## Settings and model selection

| Current serialized name or shape | Proposed replacement | Why |
| --- | --- | --- |
| [UserSettings](../src/settings.rs) `pull_page_width`, `custom_pull_width` | `pr_page_width`, `custom_pr_width` | Match `trusted_pr_authors`. Keep `auto`, `custom`, `full`. Drop the `limited` alias for `auto`. |
| `review_file_comments`, `review_attribution` | `allow_outside_diff_file_comments`, `github_review_attribution` | Identify the fallback for out-of-range selections and the GitHub review footer. |
| `annotation_width`, formerly `ai_annotation_width` | Keep `annotation_width` only | Both annotation kinds use it. Remove the old alias. |
| `deletion_lines`, `hover_delay_ms` | `deleted_lines_popup_height`, `symbol_hover_delay_ms` | Match the controls in [Code settings](../src/ui/settings.rs). |
| [Registry](../src/ui/context/models.rs) `items`, `default`, `next` | `api_models`, `default_api_model_id`, `last_allocated_api_id` | Distinguish API configuration IDs from live picker registrations. Keep `connected` and reasoning effort state out of the file. |
| `cli` array in [Codex CLI, Grok Build order](../src/ui/context/subscriptions.rs) | `cli_providers` keyed by `codex` and `grok` | Remove the dependency on picker order. Use `catalog`, `selected_model_ids`, `display_names` and `access` for today's `catalog`, `selected`, `aliases` and `access`. Display names are user data. |
| [API target](../reviewable-ai/src/models.rs) `root`, `model`, `name`, `credential` | `api_root`, `provider_model_id`, `display_name`, `credential_id` | Keep secrets outside JSON. Replace `Compatible` with `chat_completions` and `Bedrock` with `bedrock_converse` in the app's protocol enum. Drop the `Messages` alias. |
| [ModelSelection](../src/ui/context/models.rs) number or object containing `provider` and `model` | Tagged selection below | Use the same format in chat drafts, note drafts and the last-choice file. Stop using the provider's display title as identity. |

For example, a saved API selection of `7` becomes
`{"kind":"api","config_id":7}`. A CLI selection of
`{"provider":"Codex CLI","model":"example"}` becomes
`{"kind":"cli","provider_id":"codex","model_id":"example"}`.
These illustrate the new writer's output. No conversion of existing files is planned.

## Chat and note history

Follow [Book and its nested records](../src/ui/context.rs), [tool tabs](../src/ui/context/widgets.rs)
and [view snapshots](../src/shell/history.rs). Changing a Rust type name alone often
leaves JSON unchanged. Renaming a field or enum variant can change the file.

| Current field or value | Proposed change |
| --- | --- |
| `sessions.selected`, `sessions.active`, `Paths`, `References`, `Chat(index)` | Use `selected_tool_tab` and `active_chat_index`. Spell the tab kinds `call_paths`, `references`, `chat`. Keep the remembered inspection and symbol results window-local. |
| `chats[].messages`, `Message.thread`, `input.draft` | Write `turns`, `note_key` and `input.text`. Remove the explicit Serde rename to `draft`. A turn links to a local note through its key. |
| `Message.label` suffixes “Original side”, “Reviewed side”, “Original file”, “Reviewed file”, “Question only” | [Dispatch](../src/ui/context/live.rs) builds labels and [rendering](../src/ui/context/surface.rs) parses suffixes. Store model display text and a structured source scope separately. Render Before, After or Question only at display time. |
| `Location.lines.base`, `Document.original_oid`, `Proposal.column` | Use `source_side` with `before` or `after` for comparisons, `before_oid` and `start_scalar_offset`. A standalone file has no comparison side. |
| `ViewSnapshot.endpoints.before / review`, `split_ratio`, `highlight_side` | Write `before_oid / after_oid`, `before_pane_width_share` and an explicit highlight source where known. Resolve numeric sides with layout and source information. Keep requested Git refs separate from resolved endpoints. |
| `InternalPage::Ai / Cli` and their saved addresses | Use `AiModels / ShellCommand` with `reviewable://settings/ai-models` and `reviewable://shell-command`. Update route tests and [quotes](../src/ui/context/quotes.rs). Keep commit, working-tree and PR addresses. |

The snapshots above can be embedded in note locations and quote targets. They do
not imply a separately saved document-tab session. The shared dock width and stack
ratios are window state, outside [UserSettings](../src/settings.rs).

## External output and integration boundaries

| Surface | Current behavior and proposed action |
| --- | --- |
| [GitHub file comments](../src/ui/pulls/file_comment.rs) | The hidden `reviewable-range-v1` marker stores head, base, `Original` or `Current`, line bounds and path. The visible permalink repeats the side. Write `reviewable-range-v2` with `Before` or `After` in both places. Change the marker reader, link check and fixtures together. Keep the GitHub head and base IDs. Old comments remain on GitHub as file discussions without automatic v1 range restoration. |
| [GitHub reviews](../src/ui/pulls/reviews.rs) | Keep “Reviewed with Reviewable” for attribution. Keep GitHub's `LEFT`, `RIGHT`, `PENDING`, `APPROVE` and other API values. Map comparison sides at the boundary. |
| [Quotes](../src/ui/context/quotes.rs), [prompt parts](../src/ui/context/live/parts.rs) and [file lookups](../src/ui/context/live/explore.rs) | Replace comparison labels `original / reviewed` with `before / after` in generated citations and model input. Rename [exploration](../reviewable-ai/src/explore.rs) `Side::Review` to `After`. Leave user text, quoted code, provider model IDs and billing responses alone. |
| [AI request console](../src/ui/context/console/session.rs) | Rename `reviewable-session-*.json` to `reviewable-ai-requests-*.json`. Replace source labels `Raw / Ask AI` with `raw / ask_ai`. Update clipboard JSON and protocol names too. Keep logs-only exports free of dialogue. No importer or rewrite of old exports is needed. |
| [Git refs](../src/git/review.rs) and [comparison cache](../src/ui/pulls/snapshot/cache.rs) | Keep `refs/reviewable/pulls/<number>/…`. Cache keys under `code/v22/comparisons/v1/<base>-<head>.json` contain actual OIDs. The payload is an ordered pair of IDs plus a file list. Renaming internal variables leaves those bytes unchanged. If changing [ChangedFile](../src/git/mod.rs) `old_path` to `before_path`, use `comparisons/v2` and rebuild on demand. Leave unrelated [blob and tree caches](../reviewable-model/src/cache.rs) alone. |
| Credentials | Keep the keyring services under `com.launchplatform.reviewable` with [API](../reviewable-ai/src/models.rs) suffix `.ai`, [Codex](../reviewable-ai/src/installation/preferences/login.rs) suffix `.codex` and [GitHub](../src/github/credentials.rs) suffix `.github`. Dropping registry references can leave unused API credentials. Never guess an old credential from a model name or delete keyring entries during a terminology reset. |
| [Logs](../src/diagnostics/storage.rs) and [launcher](../src/cli.rs) | Keep `reviewable-0.jsonl` through `reviewable-3.jsonl`, the `revw` command and its installation paths. “CLI provider” refers to an AI integration. It does not rename the launcher or the provider executables. |

### CLI requests in exported JSON

[Dispatch](../src/ui/context/live.rs) records API and CLI chat requests in the
[console](../src/ui/context/console.rs). Only the raw request editor excludes CLI
models. The session exporter includes both current and archived traces.
Today a CLI model inherits the default `Compatible` protocol from its temporary
registry entry. Relabeling that value as `chat_completions` would misidentify the
connection. Record `provider_kind` as `cli` or `api` when starting a trace.
Write the API protocol only for API requests. Keep account and endpoint details
out of the export.

## Checks for the implementation PR

1. In temporary directories, place old files alongside an empty new profile. Verify
   default settings, no restored drafts and no inherited model selection. Check
   independent trust, approval and keyring behavior with stubs.
2. Round-trip new settings and both selection kinds. Reorder providers and reconnect
   with different runtime IDs. Verify unavailable models stay unavailable. Exercise
   concurrent windows and both locks.
3. Save and reopen a Before-side note on a renamed file, an After-side quote and
   a standalone file. Check that a display name ending in “Reviewed side” is literal.
4. Use offline GitHub fixtures for v2 comments on both sides, a stale quote, an
   ordinary file comment and a v1 marker. Confirm only verified v2 anchors restore.
   Compare clipboard and file exports with and without dialogue, including a stubbed CLI chat and a raw API request.
