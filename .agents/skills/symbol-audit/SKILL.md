---
name: symbol-audit
description: Audit Reviewable language support symbol by symbol on a real codebase, compare type hover, definitions, references, highlighting and caller paths, then reproduce, fix and report discrepancies. Use for language coverage sweeps or recurring navigation failures.
---

# Audit a language in Reviewable

Start with the language, target repository, revision and an example failure. Read AGENTS.md,
docs/design.md and docs/revision-indexing.md. Record the toolchain, target platform,
grammar, server, features, dependency availability and trust mode. Never enable a server
or execute builds for untrusted sources. Keep raw responses, paths and source text local.

## Freeze the input

1. Pin the exact commit, including the example. For a PR identify both sides and the
   comparison base. Export the target once for reuse across all builds of Reviewable.
   Keep analyzer manifests and module layout intact. Record omitted files and why.
2. Inventory tracked sources independently of Reviewable. For example, for this app run
   `git ls-files -z -- build.rs 'src/*.rs' 'reviewable-model/*.rs'`. Adapt the roots,
   extensions and build files to the language. Compare with what the app actually indexed.
3. Parse each file using its native grammar. Walk every named leaf representing a name,
   including qualified path segments, fields, shorthand, aliases and pattern variables.
   Skip duplicate compound nodes. Count parse errors, inactive branches, generated files,
   contextual keywords and macro tokens separately. Include both declarations and uses.
4. Save one row per occurrence. Key by revision, relative path and absolute byte range.
   Include spelling, parent kind, enclosing declaration and role. Derive one-based line
   and zero-based byte column from the source. Compute the server's negotiated position
   encoding separately. Test a line with a non-ASCII prefix. Reference rows use character
   columns. Never join by spelling alone.

## Observe the features

Use a temporary test inside `src/symbols` for internal APIs in a disposable worktree.
Keep the input snapshot separate from the instrumentation. Use the public UI delivery
path for reduced regressions that involve trust, revisions or stale results.

- Build a fresh syntax index with `index_repo_cached(root, None)` or use
  `SymbolIndex::reviewed_tree` for a pinned snapshot. Check skips, truncation and cache
  version. Repeat with the normal cache. Log each symbol's address and name byte.
- For each occurrence call `role_at` and `resolve_at_byte`. Save the unique target,
  alternatives or absence. Compare with toolbar actions and Ctrl/Cmd-click. Check
  local precedence, initializers, destructuring, guards, nested scopes, overloads,
  receiver types, generics, imports, re-exports and value/type namespaces.
- Invert definitions to expected uses. Compare `references_at`, `references_for_address`
  and occurrence marks. Inspect exact spans and read/write/call/value/import/type roles.
  Exclude declarations. Check same-spelling negatives, shorthand policy and omitted rows.
- For every function address inspect `call_path_for` and its underlying edges. Compare
  the grammar's actual call and callback sites with `sites_for_edge`. Check direct and
  second-hop callers, duplicate sites, recursion, test filtering, ordering, navigation
  and truncation separately. Dynamic receivers may legitimately remain unresolved.
- In a trusted project, repeat after the normal provider publishes. Log query eligibility,
  caps, server response, converted target and final UI state separately. For Rust use
  the initialization options in `src/analysis.rs`, open the same documents, wait for
  project load and query hover, definition and typeDefinition. Correlate by request ID,
  retry cancelled requests and verify every row has a terminal outcome. Check a healthy
  setup, missing dependencies, cold startup and PR cleanup. Never run extra build
  scripts or procedural macros to improve counts.
- Compare file, current diff, removed lines and dependency tabs where supported.
  Verify retry, cancellation, trust revocation and switching snapshots. Distinguish a
  disabled feature from an enabled one returning a wrong target.

## Judge and repair

Use language rules and small hand-checked examples as the oracle. A server disagreement
is a lead. Verify exact declaration ranges, conditional compilation, ambiguity, external
targets and product policy before calling it a bug. Keep missing, wrong, ambiguous,
unavailable and intentionally unsupported outcomes separate. Count both unique causes
and affected occurrences with explicit denominators. Check request IDs and file coverage
before claiming an exhaustive pass.

Group failures by shared cause. For each, write the smallest regression asserting the
observable target and excluding a plausible wrong one. Run it and verify the specific
failure before production edits. Commit tests first. Fix one coherent group per PR,
invalidate incompatible caches, rerun the unchanged tests and compare against the
frozen corpus. Inspect newly lost and newly gained targets. Run the repository checks.
When requested, get an independent adversarial review of each PR and verify fixes.

Report the revision, coverage, methodology, expected and actual outcomes, evidence
(path, line and symbol), after-state, limitations, test results and PR dependencies.
Keep representative counterexamples even when aggregate counts improve. Link the
report to the PRs and leave enough detail to repeat the pass on another language.
