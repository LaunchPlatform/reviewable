# Code intelligence for the displayed revision

## Findings from issue #89

In a checkout of `2fdcf45`, comparing `1730339` to `bceb62f` exposed three
wrong `OpenKind` references. The old session indexed files on disk and then
applied their coordinates to the review. In the review, line 611 of
`session.rs` returns `LoadRepoOutcome::Cancelled`.

| Function | Checkout line | Review line |
| --- | ---: | ---: |
| start_open_repo | 825 | 595 |
| load_repo_bundle_with_progress | 611 | 584 |
| load_repo_bundle | 716 | 686 |

1. **Wrong navigation.** The index, project manifests and symbol addresses all
   came from the checkout. Reference events dropped the originating pane and
   the caret guessed the side from the spelling. A line offset cannot recover
   a definition that exists only on the other side.
2. **Stale enrichment.** The Swift work in #75 detects review-only build
   descriptions, but both language servers run against the checkout. Identical
   build file names do not imply identical sources. A combined link map also
   retained obsolete sites when a provider returned fewer answers.
3. **Missing Rust uses.** The three reported positions are type annotations.
   In expressions such as `crate::ui::OpenKind::Reconcile`, the grammar emits
   an identifier for the qualifier. The proposed syntax resolver checks the
   enclosing module and enum variant before assigning the type reference.
   Ambiguous paths and unsupported import aliases can still require a provider.
4. **Repeated work.** Recompiling the same grammar queries for every file
   makes even warm indexes expensive. Compiled queries can be shared across
   repositories. Resolved references cannot.

The baseline at `936c560` includes #78, #79, #80, #81 and #83 through #88.
Swift support from #75 merged at `7923181` with branch tip `603c388`.
The rollout below reuses its trust prompt, server discovery, readiness
protocol and stub servers.

## Proposed source ownership

| Consumer | Input |
| --- | --- |
| Current commit, split right, unified additions and context | Pinned review commit |
| Before, split left, removed lines | Pinned merge base for three-dot comparisons, explicit base for two-dot comparisons |
| Historical commit or range | Selected endpoints, with an empty tree before a root commit |
| Files, command panel file catalog and project search | Local working tree |
| In-file find and minimap | Loaded document or pane |
| Highlighting and scope headers | Loaded file lines or pinned blobs with their respective paths |
| Context, Ctrl/Cmd-click, references, pins, edge and call-path navigation | Index of the originating pane |

Workers resolve branch labels before loading a comparison. The original path
of a rename is used on the left. Gitoxide reads regular files from the pinned
tree without a system Git fallback. A missing blob never authorizes a checkout read.
The indexer collects Cargo manifests alongside source files. Raw UTF-8 byte
offsets identify names in Git objects. Display selections use character
columns. LSP requests use UTF-16 positions. The CR in CRLF belongs to the raw
blob. Files with unsupported text or sizes can make an index partial.

The current index is published first. The same worker builds the original
index next. Switching between Files and a diff, changing endpoints or replacing
the session cancels obsolete work and drops its receiver. Generations guard
completion. A refresh after a pull or a worktree edit resolves fresh inputs.
There is no filesystem watcher. Reopening a changed file checks its content
against the worktree index. A change confined to another file can require
an explicit refresh.

Indexed definitions, references and call-site visits keep the side, source path, commit or worktree blob identity, line,
character span and expected text. Restore validates the loaded destination
before replacing the editor. A missing or changed destination fails the
visit and preserves the previous view. Before-side navigation opens split
view so a removed target is visible.

## Cache and resource policy

The active comparison covers two source snapshots. Semantic enrichment
keeps the current syntax index for immediate trust revocation. Workers can
also hold transient copies while constructing a new graph. Opening a plain
file selects a worktree index. No index is created for every branch or every
history entry. The existing format-versioned blob cache shares extraction by
grammar and content. Unchanged paths with matching blob IDs and grammars also
share the same immutable file model in memory across the two panes. The project cache verifies the ordered paths, grammars
and blobs. Project resolution, Rust module paths, type facts and call edges
are rebuilt for the selected snapshot even when only a manifest changed.
No provider results are persisted. A new commit does not invalidate unchanged
file archives. A change in persisted extraction semantics requires a format
version bump.

The worker respects the existing file count and byte limits. Cache maintenance
protects the union of both snapshots' blobs in one batch. Set
`REVIEWABLE_CACHE_BYTES` for a soft disk budget and
`REVIEWABLE_CACHE_DIAGNOSTICS=1` for counts and timing. The disk budget is
opt-in. See [performance measurements](performance.md).

A single mutable graph would need dependency invalidation for changed imports,
manifest roots and new competing definitions. Separate resolution makes these
changes explicit. The cost is separate project tables and a second resolution pass. Measure those costs before adding prefetching or
incremental project updates.

## Language boundary

Python uses the built-in language registry for detection, grammar, definitions,
scopes and reference roles. The common extractor produces packed facts. Shared
resolution and the UI consume those facts for any snapshot without starting
a server. Rust adds a module walk, receiver types and enum qualification.
Swift and Rust can request semantic enrichment of the current index.

A host grant permits one provider to run on this index. The optional [container worker](isolated-analysis.md) uses the indexed Rust or Swift snapshot.
The host provider worker checks indexed sources for its language and known build
inputs such as Cargo.lock and Package.resolved against the checkout before
and after a successful run. Tracked language inputs under skipped directories
in the review or checkout commit disable the affected provider. Untracked
files in skipped directories, external dependencies and transitive build
state remain outside this check. Only a unique indexed declaration matching the
target path, name and line can receive a link. Same-line overloads may
remain unresolved. A missing, incompatible, cancelled or untrusted
provider leaves syntax available. One trust choice authorizes the selected provider for this snapshot.
Each publication replaces the provider's own links, including empty results.
The session generation, root, active revision and trust guard installation.
Switching to Syntax parse only cancels analysis and clears semantic links, the
current cursor target and transient hover actions. A pending refresh cannot
restore a trust grant revoked while the repository was opening.
The original pane uses syntax. Reviewable does not prepare or execute a
historical Swift package to answer a query.

After trusted Rust analysis, resting the pointer on a name for 200 ms
requests its type or signature from the same rust-analyzer process.
The toolbar displays a compact line of plain text, even for a local with
no navigation actions. A missing response leaves the regular actions intact.
The worker uses indexed source text and keeps the connection until the
last copy of that analyzed index is dropped. A PR server can reload Cargo metadata
even after indexing. Its temporary Rust sources and Cargo manifests stay on
disk until the worker stops the server and removes that snapshot. After closing
the window, Reviewable allows up to half a second for pending PR cleanup.
A crash, slow cleanup or a busy analyzer can leave a `reviewable-pr-*` directory
in the system temporary folder. Hovering never starts a server or changes trust.
Only the current pane supports Rust type information.

Opening dependency source keeps the local diff's revision index alive.
Returning to the same comparison reuses it. Changing the source revisions
or switching to the worktree still selects a fresh index. For a trusted PR,
Reviewable retains at most one hidden comparison while its tab remains open.
Returning checks the PR number, revision, project trust and author identity
before using the saved analysis. Closing the review tab or revoking trust
releases it. One-time reviews do not retain analysis.

To add Kotlin, register a grammar and `.kt` and `.kts` detection, implement
the existing Language hooks for declaration spans, scopes, imports and use
roles, and supply highlight queries. Test shadowing and qualified references
with the same divergent comparison fixture. Add a project resolver only for
language-specific rules. A future semantic adapter must declare its source
and build inputs, trust requirements and supported queries, convert protocol
positions against the supplied text, and return validated in-project links.
It must not select Git revisions or implement navigation.

## Review and rollout

Review in dependency order. Run the workspace checks and challenge each
boundary with a counterexample before widening support.

1. Source reader and project resolution. Test cold and warm caches, manifest-only
   changes, an empty tree, deletion, invalid revisions and cancellation.
2. Pane routing and history. Run the OpenKind fixture, rename and branch movement
   tests, repeated calls, Unicode, CRLF and a dirty target with the same token.
3. Providers. Inject late and empty responses, revoke trust during a run and
   edit a build file without changing the caller. Verify the other provider
   keeps its links.
4. Performance. Compare release medians and peak memory on the same host.
   Historical semantic workspaces remain a separate proposal requiring
   isolation, explicit execution policy and resource limits.
