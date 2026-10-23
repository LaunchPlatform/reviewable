# Refactor report

21 October 2026. Branch `refactor/code-reorg`, cut from `master` at `64a31e2`, then merged with `master` at `dc7d1e6` (see [Merge with master](#merge-with-master)).

## Summary

The three largest modules (`ui/text_view.rs`, `symbols.rs`, `git.rs`) and four more are now directories of small files with one job each. The `git` → `symbols` → `index_files` → `git` module cycle is gone. The gate is green: fmt, clippy with `-D warnings`, 163 tests (144 on `master`), `cargo deny check`, and rustdoc with `-D warnings`. Fifteen more Clippy lints are enforced in the workspace. Three bugs were found and fixed, and one regression the split itself caused was found after the merge and fixed (see [Regression: Ctrl+click on a `self` call into another file](#regression-ctrlclick-on-a-self-call-into-another-file)). Each has a test that fails without the fix.

- A SHA-256 repository was indexed with SHA-1 blob ids, because this gitoxide build cannot open it and there was no fallback for the object format.
- With a wide stored Explain width, shrinking the window squeezed the center diff to zero width.
- The `git` binary fallback reported a rename as `R100` where gitoxide reports `R`.

The CLI (`reviewable [path]`), the `storybook` binary, and the public `reviewable::ui::find` path are unchanged.

A later branch, `refactor/ui-components-find-bar`, split the find bar into a search engine, a reducer, and a widget, moved the stories into the library behind a `storybook` feature, and changed the `reviewable::ui::find` types. See [ui-components.md](ui-components.md).

## Initial assessment

The workspace is two crates. `reviewable-model` (Tree-sitter extraction, symbol addresses, rkyv cache) is well factored and tested. The `reviewable` app crate held most of its logic in a few very large files:

| File | Lines (with tests) |
| --- | --- |
| `src/ui/text_view.rs` | 3,907 |
| `src/symbols.rs` | 3,256 |
| `src/git.rs` | 1,854 |
| `src/ui/app.rs` | 1,692 |
| `src/symbol_identity.rs` (tests only) | 1,045 |
| `src/shell.rs` | 709 |

Strengths: a clear `Cmd` queue between drawing and state changes, a strict gitoxide-first rule with a narrow binary fallback, no `unsafe`, and a large behavior-level test suite. The baseline was green on fmt, clippy, and 139 tests.

Problems found on review:

- A module cycle. `git` read `symbols::MAX_FILE_BYTES`, `symbols` called `index_files`, and `index_files` called `git::skip_dir`. The working-tree walk lived in `git` although it is not Git.
- `ui/text_view.rs` mixed pointer arbitration, identifier scanning, selection, the hover toolbar, row painting, deletion marks, the hunk bar, per-frame input, and two Git reads.
- Four test modules each defined their own temp-dir helper, named by nanosecond timestamp, so parallel tests could collide.
- `#[allow]` was used in six places. `AGENTS.md` asks for `#[expect]` with a reason.
- The string literal `"function"` (and `"field"`, `"binding"`) was compared in about 50 places.
- `symbol_position` and `symbol_in` did a linear scan over all symbol origins, called inside loops.
- `git::object_hash` used gitoxide only. This gitoxide build opens SHA-1 repositories only, so a SHA-256 repository returned `None` and the indexer hashed its blobs as SHA-1.
- The binary-backend functions in `git` had 18% line coverage. Nothing checked that the fallback returns the same data as gitoxide.

## Tool findings

| Tool | Before | After |
| --- | --- | --- |
| `cargo build` / `cargo test` | green, 139 tests | green, 157 tests; 163 after the merge and the regression fix |
| `cargo fmt --check` | clean | clean |
| `cargo clippy --all-targets --all-features -D warnings` | clean | clean, with 15 more lints enforced |
| Clippy pedantic + nursery survey | 396 findings | 337 findings; 347 after the merge |
| `cargo machete` | no unused dependencies | no unused dependencies |
| `cargo audit` (548 crates) | 0 vulnerabilities, 4 unmaintained warnings | same, ignored in `deny.toml` with reasons |
| `cargo deny check` | no `deny.toml` | advisories, bans, licenses, sources ok |
| `cargo outdated --root-deps-only` | `sha1` 0.10.7 → 0.11.0, `sha2` 0.10.9 → 0.11.1 | all up to date |
| rustdoc `-D warnings` | 1 broken intra-doc link | clean |
| `cargo semver-checks` | not applicable | both crates are `publish = false` and the app is not a library |
| `cargo llvm-cov` | see Tests and coverage | see Tests and coverage |

Clippy pedantic + nursery, first survey, largest groups: `missing_const_for_fn` 68, `must_use_candidate` 60, `map_unwrap_or` 40, `redundant_pub_crate` 22, `too_many_lines` 20, `suboptimal_flops` 19, `cast_possible_truncation` 18, `option_if_let_else` 17, `format_push_string` 13, `similar_names` 11, `cast_precision_loss` 11, `assert_is_empty` 11.

Fixed, because each fix is a real improvement:

- `format_push_string` in non-test code, replaced with `write!`.
- `assigning_clones`, replaced with `clone_into` / `clone_from`.
- `redundant_clone`, `needless_collect`, `cloned_instead_of_copied`, `redundant_closure_for_method_calls`.
- `manual_let_else`, `needless_continue`, `manual_midpoint`.
- `zero_sized_map_values`: a `HashMap<u32, ()>` wrapper became `HashSet<u32>`.
- `unnecessary_wraps`: `placed_name` never fails.
- `ref_option`: `&Option<T>` parameters became `Option<&T>`.
- `elidable_lifetime_names`, `derive_partial_eq_without_eq`, `use_self`, `inconsistent_struct_constructor`, `bool_to_int_with_if`.
- The `as u32` line counts in the unified-diff writer, now checked conversions.

Fifteen of those lints now sit at zero findings and are enforced in `[workspace.lints.clippy]`: `assigning_clones`, `cloned_instead_of_copied`, `derive_partial_eq_without_eq`, `elidable_lifetime_names`, `implicit_clone`, `manual_let_else`, `needless_collect`, `redundant_clone`, `redundant_closure_for_method_calls`, `ref_option`, `semicolon_if_nothing_returned`, `uninlined_format_args`, `unnecessary_wraps`, `use_self`, `zero_sized_map_values`.

Left alone on purpose:

- `missing_const_for_fn`, `must_use_candidate`: noise for a binary crate with no external callers.
- `redundant_pub_crate`: all 22 are in `reviewable-model/src/language/syntax.rs`, where `pub(crate)` on items of a private module states their intended reach.
- `map_unwrap_or`, `option_if_let_else`: style preferences, and the rewrites read worse.
- `needless_pass_by_ref_mut` on `&mut egui::Ui`: false positives, because egui widgets take `&mut Ui`.
- `cast_*` on pixel and color math: values are clamped first.
- `suboptimal_flops`: the `mul_add` rewrites are harder to read in layout math and can change rounding.
- `suspicious_operation_groupings`: false positives.
- `too_many_lines`, `similar_names`, `struct_excessive_bools`: judgment calls in UI code.
- `or_fun_call` on cheap egui getters.

`deny.toml` follows the policy in `docs/design.md`: the license allow list as written, `yanked = "deny"`, wildcards denied, duplicate versions warn, and unknown registries and Git sources denied. Four crates need a license outside the list. Each gets a per-crate exception rather than a global allowance: `clipboard-win` and `error-code` (BSL-1.0, via `arboard`), `epaint_default_fonts` (OFL-1.1 and Ubuntu-font-1.0, egui's bundled fonts), and `option-ext` (MPL-2.0, via `directories`). The four unmaintained advisories (`ttf-parser`, `zbus_names`, `zvariant`, `zvariant_derive`) are transitive through eframe's title-bar fonts and AT-SPI accessibility bridge, and are ignored with that reason. Duplicate versions (23 crates, mostly the winit and objc2 graph) warn as the policy says.

## Plan

Written before any code moved. The goal is code that one person or one assistant can hold in context: small modules with one job, I/O at the edges, and no module cycles. Behavior and the CLI surface (`reviewable [path]`, the `storybook` binary, and `reviewable::ui::find`) stay the same.

1. Shared test support. Four test modules each define a `TempDir` and a nanosecond-named directory. One `test_support` module replaces them, with a per-process counter so parallel tests cannot collide.
2. Break the module cycle. `git` reads `symbols::MAX_FILE_BYTES`, `symbols` calls `index_files`, and `index_files` calls `git::skip_dir`. The working-tree walk (`TreeNode`, `skip_dir`, `safe_rel`, `read_worktree_file`) is not Git, so it moves to a `worktree` module that `git` and the indexer both use. The byte cap comes from `reviewable_model`.
3. Split `git.rs` (1,380 lines of code) by backend. `git/mod.rs` keeps the public API and the gitoxide-first fallback. `git/gix.rs` holds gitoxide calls. `git/cli.rs` holds the `git` binary calls and the parsers for its output. `git/unified.rs` is the pure unified-diff writer.
4. Split `symbols.rs` (1,420 lines of code). The index type and its projection from the file model stay in `symbols/mod.rs`. Name resolution, the call graph, located call sites, and `PackedFile` line arithmetic each get a file. `index_files.rs` and the test-only `symbol_identity.rs` move under `symbols/`. The per-symbol origin lookup is a linear scan inside loops, so it becomes a hash map. The `"function"` string literal repeated in about 50 comparisons becomes one constant.
5. Split `shell.rs` into tab history and local notes.
6. Split `ui/text_view.rs` (3,080 lines of code), the largest module. Pointer arbitration, identifier scanning, text selection, the hover toolbar, the hunk bar, deletion marks, row painting, and the per-frame input handlers get their own files under `ui/text_view/`. Git reads in that file (`ensure_jump_diff`, `run_highlight`) move out of the view.
7. Split `ui/app.rs` (1,670 lines of code). Column layout, icon fonts, background jobs (indexer and highlighter threads), the find-bar glue, session loading, and the command dispatcher each get a file under `ui/app/`. `eframe::App` stays in `ui/app/mod.rs`.
8. Fix the worthwhile pedantic and nursery Clippy findings, and turn on the few that held at zero so they stay fixed.
9. Add `deny.toml` with the policy in `docs/design.md`, and fix what it reports.
10. Add tests where coverage shows real behavior without a test.

What stays: the `Cmd` queue between drawing and state changes, `reviewable-model` as the only crate that touches Tree-sitter extraction and rkyv, and the gitoxide-then-binary rule. No trait is added for Git. There is one implementation of each backend, and the fallback is a two-closure helper that already reads well.

### How the work differed from the plan

- The gitoxide backend is `git/oxide.rs`, not `git/gix.rs`. A module named `gix` would shadow the `gix` crate inside `git/`.
- The `git` binary output parsers got their own file, `git/cli_output.rs`, so the parser tests can reach the private row types without widening them.
- `run_highlight`, `join_lines`, and `content_hash` moved to `ui/app/jobs.rs`. `ensure_jump_diff` moved to `ui/app/session.rs` next to `open_diff`, its only caller.
- A folder-picker file (`ui/app/picker.rs`) was added for `browse_start`, `home_dir`, `child_dirs`, and the picker window.
- `sha1` and `sha2` were upgraded to 0.11, since `cargo outdated` flagged them and only `reviewable-model` uses them.
- Step 10 went further than planned. A parity test between the two Git backends and a sweep test over column widths each found a bug.

## Module layout

Line counts include each file's inline tests.

Before (`src/`):

```text
bin/storybook.rs        377
diff.rs               1,198
git.rs                1,854
graph.rs                744
highlight.rs            237
index_files.rs          232
lib.rs                   10
main.rs                  15
shell.rs                709
symbol_identity.rs    1,045   tests only
symbols.rs            3,256
ui/app.rs             1,692
ui/call_path.rs       1,086
ui/explain.rs         1,252
ui/file_icons.rs        420
ui/find.rs            1,219
ui/mod.rs               423
ui/notes.rs             392
ui/sidebar.rs           211
ui/tabs.rs              742
ui/text_view.rs       3,907
ui/viewer.rs            655
```

After (`src/`):

```text
bin/storybook.rs        377
diff.rs               1,198
git/
  mod.rs                320   public API, prefer_gix fallback, shared types
  oxide.rs              336   gitoxide backend
  cli.rs                222   git binary backend
  cli_output.rs         230   name-status and numstat parsers
  unified.rs            225   pure unified-diff writer
  tests.rs              541
graph.rs                744
highlight.rs            239
lib.rs                   10
main.rs                  15
shell/
  mod.rs                332   symbol activation, occurrences, re-exports
  history.rs            295   tab strip and back/forward history
  notes.rs              133   local review notes
symbols/
  mod.rs                369   SymbolIndex, kinds, projection from the file model
  resolve.rs            390   name resolution and roles
  call_graph.rs         322   callers and call paths
  call_sites.rs         359   located call sites
  packed.rs              60   PackedFile line and byte arithmetic
  index_files.rs        211   working-tree indexer
  identity_tests.rs   1,019   tests only (was symbol_identity.rs)
  tests.rs            1,873
test_support.rs          79   TempDir and git helper for tests
ui/
  app/
    mod.rs              541   ReviewApp::new, eframe::App, top and status bars
    commands.rs         156   Cmd dispatch
    find_bar.rs         188   find-bar glue
    icons.rs             50   Phosphor icon font and buttons
    jobs.rs             284   index and highlight threads
    layout.rs           243   column widths and drag handles
    picker.rs           140   folder picker
    session.rs          396   open repo, branches, diffs, files
  call_path.rs        1,071
  explain.rs          1,253
  file_icons.rs         420
  find.rs             1,219
  mod.rs                420
  notes.rs              392
  sidebar.rs            211
  tabs.rs               741
  text_view/
    mod.rs              662   paint_center, spans, view keys, re-exports
    pointer.rs          209   which widget owns the pointer
    idents.rs           241   identifier scanning
    selection.rs        334   text selection and copy
    hover.rs            220   hover toolbar anchoring
    row.rs              625   row painting, colors, underlines
    hunks.rs             96   hunk bar
    deletions.rs        223   deletion marks
    document.rs         277   scrolling and inline note blocks
    input.rs            374   per-frame input handlers
    wheel.rs             71   wheel over the hover toolbar scrolls the code
    tests.rs          1,273
  viewer.rs             658
worktree.rs             287   working-tree walk and file reads
```

Dependencies between modules now point one way: `worktree` ← `git`, `worktree` ← `symbols::index_files`, and `ui` ← everything. Items moved into a submodule keep the reach they had before (`pub(in crate::ui)` only where another `ui` module calls them). Everything else was narrowed to `pub(super)`, and checked against the compiler.

## Behavior changes

All other commits only move code.

- `git::object_hash` falls back to `git rev-parse --show-object-format` when gitoxide cannot open the repository. A SHA-256 repository now gets SHA-256 blob ids in the cache key instead of SHA-1. gitoxide reads the format from `extensions.objectFormat` in the config snapshot. (`9a10b97`)
- The binary backend reports a rename or copy status as one letter (`R`, `C`), like gitoxide, instead of `R100`. The sidebar already drew only the first letter, so nothing on screen changes. (`c1fc55a`)
- The center column keeps its minimum width when a stored Explain width is wider than the window allows. Before, the center could collapse to zero after the window shrank. (`66fbdd9`)
- `WorktreeError` is a typed error for the working-tree reads. Its messages are the same strings as before.
- A `self.method()` call resolves to a method on another impl block of the same type in any file, however each impl writes the type's path. The tree cache format moved to `v4`, so trees cached with the old targets are rebuilt.

## Review rounds

Round 1, after each split:

- Rebuilt after every move and let the compiler drive visibility.
- Ran a narrowing pass that dropped every moved item from `pub(in crate::ui)` to `pub(super)` and widened back only what the compiler rejected. Eight items in `ui/app` and nineteen in `ui/text_view` need the wider reach.
- Regrouped imports to std, external, crate.
- Checked that every new file has a module doc.
- Checked that no doc comment was lost: `///` counts per split module are equal or higher.
- Searched docs and comments for stale file paths.

Round 2, with every tool rerun from a clean state:

- Reran the gate, `cargo deny`, `cargo machete`, `cargo audit`, a release build, and rustdoc with `-D warnings`.
- Rustdoc found an unresolved link to `resolve_role`, which predates this branch. Fixed.
- The new backend parity test found the `R100` mismatch, and the column sweep found the collapsed center. Both fixed, and both tests were confirmed to fail without the fix.

Round 3, after writing this report:

- Reread the full `master..HEAD` diff against this report.
- Reran the gate and confirmed the commit list, the numbers above, and the remaining issues below.

## Tests and coverage

163 tests pass after the merge and the regression fix: 148 in `reviewable`, 15 in `reviewable-model`. `master` at `dc7d1e6` has 144. Before the merge the branch had 157 against 139 on `master` at `64a31e2`. Every test on `master` is on this branch, under the same name or, for the two `git.rs` tests that moved to `worktree.rs` and `git/cli_output.rs`, split by module. New tests:

- `gitoxide_and_the_binary_agree_on_a_diverged_history`. It runs `toplevel`, `branches`, `default_branch`, `current_branch`, `merge_base`, `name_status`, `file_diff`, `blob_text`, and `object_hash` on both backends against one repository with an add, edit, delete, and rename, and requires the same result.
- `both_backends_use_a_two_dot_diff_without_a_merge_base` and `the_binary_reports_a_missing_blob_and_rejects_a_missing_rev`.
- `object_hash_reads_sha256_and_linked_worktrees`.
- `nul_numstat_takes_the_new_path_of_a_rename`.
- `columns_fill_the_window_and_keep_the_center_minimum_when_it_fits`, a sweep over window widths and stored preferences. It checks that the widths fill the window, that none is negative, that the center minimum and the collapsed Explain strip hold, and that the rectangles never overlap.
- `a_three_dot_diff_colors_the_old_side_from_the_merge_base` (and the two-dot case), plus `a_plain_file_is_colored_from_the_loaded_text_alone`.
- Folder-picker tests: directories only, sorted, symlinks skipped, and where browsing starts for a typed path.
- `a_stored_note_orders_its_lines_and_fills_a_missing_address`.
- Four `worktree` tests carried over with the module.

Coverage from `cargo llvm-cov --workspace --all-features`, measured before the merge:

| | Lines | Uncovered | Line coverage |
| --- | --- | --- | --- |
| Before (`master`) | 20,727 | 6,586 | 68.2% |
| After | 17,888 | 6,220 | 65.2% |

The two percentages are not comparable. `cargo llvm-cov` skips files named `tests.rs`, and the splits moved about 2,800 instrumented lines of inline tests (which count as covered) into such files. Uncovered lines are the fair number: 366 fewer. The `git` binary backend, `git/cli.rs`, went from 17.7% to 81.7% line coverage (measured right after the split, before the parity tests). By area:

| Area | Uncovered before | Uncovered after |
| --- | --- | --- |
| `git` (now `git/*`) | 384 | 149 |
| `symbols` and the indexer | 170 | 120 |
| `shell` | 78 | 63 |
| `ui/app` | 1,192 | 1,154 |
| `ui/text_view` | 2,040 | 2,001 |

Most of what stays uncovered is egui painting and input handling in `ui/`, plus `main.rs` and `storybook.rs`. Those are checked by running the app.

### Smoke test

Run on Linux under X11 against this repository, with `refactor/code-reorg` as the review branch and `master` as the base:

- The window opened, listed 67 changed files, and indexed 71 files and 8,799 symbols.
- A file diff rendered in Unified and Split with syntax colors.
- Next hunk moved to the first hunk.
- Ctrl-click on a field access jumped to the field definition and filled Explain with its symbol address and the other candidates.
- Ctrl+F found 25 matches on the focused side.
- Closing the window exited with code 0.
- `storybook` opened its find-bar stories through `reviewable::ui::find` and exited with code 0.

## Merge with master

`master` moved on after the branch was cut, with two commits: `c637868` (code-row pointer ownership from that row's response) and `dc7d1e6` (a `self` call resolves on another impl of the same type, and a wheel over the hover toolbar keeps scrolling the code). Together they added about 730 lines to `src/ui/text_view.rs`, which this branch had split. The branch merges `master` in a regular merge commit. Nothing was rebased or force pushed.

Git merged `reviewable-model/src/model.rs`, `reviewable-model/src/tree.rs` (the `self` call resolution), and `src/ui/mod.rs` (`RowGeom` and `DeletionGeom` gain the widget `id`, and `CodeState` loses the `owns_pointer` flags) without conflicts. The three files the branch had split were ported by hand:

- `src/ui/text_view.rs`:
  - `ui/text_view/pointer.rs` gains `code_row_owns_pointer` and `deletion_mark_owns_pointer`, which read each row's and mark's response by id.
  - `row.rs` and `deletions.rs` record that id instead of setting the flags.
  - `hover.rs` gains `toolbar_pose`.
  - The new `wheel.rs` holds `code_scroll_after_wheel`, `toolbar_scroll_offset`, and `CodeWheel`.
  - `document.rs` applies the toolbar wheel in `scroll_document`.
  - `mod.rs` carries `hover_bar` and the prior viewport through `PaintEnv`.
  - `input.rs` uses the new pointer and toolbar helpers.
- `src/ui/app.rs`: the `hover_bar` field of `CenterPaint` is set in `ui/app/mod.rs`.
- `src/symbols.rs`: the module doc change is in `symbols/mod.rs`, and the new test is in `symbols/tests.rs`.

Master's tests came across unchanged except for module paths. That includes the frame-driven gesture and wheel tests, which run `begin_frame_selection`, `paint_center`, and `finish_frame_selection` on a real `egui::Context`. Master deleted three claim-level pointer tests and replaced them with those frame tests, and the merge drops them as well. The pedantic survey rose from 337 to 347. All ten new findings are in the ported code, and none of them is an enforced lint.

Smoke test after the merge, on the same setup as below: the window listed 69 changed files and indexed 72 files and 8,991 symbols. A drag on a code row selected the word under it and opened the hover toolbar. A wheel with the pointer over the toolbar scrolled the code from line 1 to line 23. The close button exited the app with no panic.

## Regression: Ctrl+click on a `self` call into another file

After the merge, Ctrl+click on `self.navigate(dest, new_tab)` in `ui/app/commands.rs` did not jump, although Explain listed call paths into `navigate`. On `master` the same click in `ui/app.rs` jumps to `ui/tabs.rs`.

Cause: a method call on `self` that the file cannot resolve falls back to the cross-file tree. The tree matched the caller's impl type to the callee's impl type as written text. On `master` every impl was spelled `impl super::ReviewApp`, so the text matched by coincidence. The split files under `ui/app/` and `ui/text_view/input.rs` have to write `impl crate::ui::ReviewApp`, because `super` is a different module there, and `ui/tabs.rs` still writes `super::ReviewApp`. The two strings differ, so the call had no target. Explain showed some call paths only because `ui/call_path.rs` also writes `super::ReviewApp`. The callers `apply` in `commands.rs` and `ui` in `ui/app/mod.rs` were missing from it for the same reason, and appear after the fix.

Scope: 35 of the 161 `self.method(` calls in `src/` lost their jump. Examples are `navigate`, `jumped_view`, `remember_visit`, and the tab commands in `commands.rs`, and `poll_index`, `sync_find_view`, and `apply` in `ui/app/mod.rs`. `set_review`, `open_input`, and `set_base` still worked, because `commands.rs` and `session.rs` both write `crate::ui::ReviewApp`. On `master` all of these calls resolved.

Fix (in `reviewable-model`): impl types match by `type_key`, the bare type name. The trait of `Trait for Type`, a reference, a lifetime, generic arguments, and the module path are dropped before the compare. Both the cross-file tree lookup and the same-file impl scope use it. If two different types share the name and both define the method, the call stays unresolved rather than jumping to a guess. After the fix all 161 calls resolve. `self_call_resolves_to_a_method_in_another_file_that_names_the_type_by_another_path` covers this case, a trait impl on `&'a mut` of the type, an unknown receiver, and the tie, and it fails without the fix. The cache's `FORMAT_VERSION` is now `v4`. The tree cache is keyed by file contents only, so without the bump an unchanged repository would keep the old targets.

Smoke test: Ctrl+click on `navigate` in `ui/app/commands.rs` opened `ui/tabs.rs` at line 121 on `pub(super) fn navigate`.

## Remaining issues

- `ui/explain.rs` (1,253 lines), `ui/find.rs` (1,219), `diff.rs` (1,198), and `ui/call_path.rs` (1,071) are still large. About half of each is tests. They have one job each, so they were left for a later pass.
- With Explain collapsed, the center minimum is not enforced against a wide sidebar. At 780 pixels a 520-pixel sidebar leaves the center 224 pixels wide. The code limits the rule to an open Explain on purpose, so it was not changed.
- `MAX_SYMBOLS_PER_FILE` only sets `truncated`. It does not stop indexing a file.
- `shell::external_doc_url` always returns `None`. It is a placeholder. `docs/design.md` says the app does not open a doc page because none is known.
- 23 crates appear in more than one version, mostly in the winit and objc2 graph. They warn under the policy.
- Git tests take about 30 seconds because each one shells out to `git` to build a repository.
- Nextest, typos, and a coverage gate are still not wired up, as `docs/design.md` says.
- Running the app on a bare Linux VM needs `libxkbcommon-x11` and a Vulkan or GL driver. That is an environment requirement of winit and wgpu, not of this code.
