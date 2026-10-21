# Refactor report

21 October 2026. Branch `refactor/code-reorg`, cut from `master` at `64a31e2`.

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
