# Stored names and external formats

Reviewable uses the [glossary](../GLOSSARY.md) across saved settings, local conversations and generated output. This reference replaces the storage proposal. It describes the application-owned formats and the boundaries where other software determines the names.

## Starting fresh

The application keeps its platform directories under `ProjectDirs::from("io.amendable", "Amendable", "reviewable")`. Missing files start with defaults. A malformed file at a new path still reports a problem. The application neither migrates nor deletes the old files. Preserve copies separately if you need to read older conversations.

| Current file | Reset and ownership |
| --- | --- |
| Config [user-settings.json](../src/settings.rs) | Replaces `settings.json`. Recent projects, trusted PR authors, repository image grants and other preferences start fresh. Temporary and backup names use the new filename. |
| Local data [chat-and-notes.json](../src/ui/ai/chat_store.rs) | Replaces `context-v3.json`. Chats, local notes and their drafts start empty. One window holds `chat-and-notes.lock` while its writer is alive. |
| Local data [model-registry.json](../src/ui/ai/model_preferences.rs) | Replaces `ai-models.json`. Configure API models and CLI model choices again. A short-lived `model-registry.lock` and a check against the previous file protect edits across windows. |
| Local data [last-model-selection.json](../src/ui/ai/model_preferences.rs) | Replaces `ai-selection.json`. The last choice is written by atomic replacement separately from the pinned default. |

[Executable approvals](../reviewable-ai/src/installation/preferences.rs) remain in `cli-approvals/`, including `codex.json`, `grok.json` and the lock. A remembered sign-in can reconnect. [Project trust](../src/analysis.rs) still uses per-root `trust/` files with `trusted` or `syntax`. It is independent of PR author trust.

The keyring service names under `com.launchplatform.reviewable` keep their [API](../reviewable-ai/src/models.rs) `.ai`, [Codex](../reviewable-ai/src/installation/preferences/login.rs) `.codex` and [GitHub](../src/github/credentials.rs) `.github` suffixes. Windows reads the Codex service for legacy UUID references. New Windows logins use `dpapi-v1:<uuid>`. After account verification, legacy references become `dpapi-v1:legacy:<uuid>` so removal can retry interrupted cleanup. Reviewable stores only user-scoped DPAPI ciphertext in `cli-approvals/codex-<uuid>.dpapi`. A missing or unreadable encrypted file never falls back to Credential Manager. Resetting a registry can leave unused credentials. Never infer a credential from a model name.

## Settings and model identity

- Code and PR settings use `deleted_lines_popup_height`, `symbol_hover_delay_ms`, `annotation_width`, `pr_page_width` (`auto`, `custom`, `full`), `custom_pr_width`, `allow_outside_diff_file_comments` and `github_review_attribution`.
- [ModelRegistry](../src/ui/ai/models.rs) stores `api_models`, `default_api_model_id`, `last_allocated_api_id` and `cli_providers`. CLI model registrations and manual reasoning effort choices stay in memory. [CLI preferences](../src/ui/ai/cli_providers.rs) are keyed by `codex` and `grok` with `catalog`, `selected_model_ids`, `display_names` and `access`. The optional `catalog_efforts` maps provider model IDs to the supported `levels` and `default` from the last verified catalog. A successful refresh replaces this map even when the model IDs stay the same.
- [API configurations](../reviewable-ai/src/models.rs) use `api_root`, `provider_model_id`, `display_name` and `credential_id`. Protocols are `chat_completions` and `bedrock_converse`. Secrets stay out of JSON.
- Drafts and the last-choice file use tagged selections. An API choice looks like `{"kind":"api","config_id":7}`. A CLI choice looks like `{"kind":"cli","provider_id":"codex","model_id":"example"}`. A matching registered CLI model resolves that choice, including offline for a remembered Codex sign-in. Sending requires verification on the live connection. Creating a missing registry reserves API IDs still referenced by saved chats and notes before publishing it.

## Conversations and source locations

[Tool tabs](../src/ui/ai/widgets.rs) distinguish `selected_tool_tab` from `active_chat_index`. Saved tab kinds are `call_paths`, `references` and `chat`. The remembered inspection and its results are window-local. [Chat turns](../src/ui/ai.rs) live in `turns`, link to local notes by `note_key`, and store model display names separately from source scope. Draft text lives in `input.text`.

The location records the comparison `source_side` as `before` or `after` when applicable. Standalone files have no comparison side. A document can include a `before_oid` and a Before path. A proposed note uses `start_scalar_offset`. Embedded [view snapshots](../src/shell/history.rs) separate requested refs from `before_oid` and `after_oid` endpoints and record `before_pane_width_share` and `highlight_source`. Internal routes include `reviewable://settings/ai-models` and `reviewable://shell-command`. Dock geometry stays in memory.

## Outputs and external contracts

- [GitHub file comments](../src/ui/pulls/file_comment.rs) use `reviewable-range-v2` and Before or After in both the marker and visible link. The reader verifies the link and quoted range. Older v1 comments remain file discussions on GitHub. The API still requires `LEFT`, `RIGHT`, `PENDING`, verdicts and GitHub object IDs. Attribution remains “Reviewed with Reviewable”.
- [Quotes](../src/ui/ai/quotes.rs), [prompt parts](../src/ui/ai/live/parts.rs) and [file lookups](../src/ui/ai/live/explore.rs) use Before and After for comparison sources. Provider model IDs, quoted text and billing responses retain their original values.
- [AI request console exports](../src/ui/ai/console/export.rs) use `reviewable-ai-requests-*.json`. JSON distinguishes `raw` from `ask_ai`, and `provider_kind` is `api` or `cli`. Only API requests include a protocol. Logs-only exports omit dialogue. Exports cover requests captured in this window, including archived traces. They cannot restore chats.
- [Git refs](../src/git/review.rs) retain `refs/reviewable/pulls/<number>/…`. [Comparison caches](../src/ui/pulls/snapshot/cache.rs) retain the ordered OID pair, file list and `comparisons/v1` layout. The [blob and tree caches](../reviewable-model/src/cache.rs), [diagnostic logs](../src/diagnostics/storage.rs) and [revw launcher](../src/cli.rs) retain their paths.
