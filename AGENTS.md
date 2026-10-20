# Agent notes

Reviewable is a desktop prototype. Product intent lives in [docs/design.md](docs/design.md). This tree is only the local review shell.

- Edition 2024. The compiler pin is `rust-toolchain.toml` (1.99.1), with clippy and rustfmt.
- `rustfmt.toml` sets `style_edition`, `edition`, and `newline_style`. Stable rustfmt 1.99.1 rejects `group_imports` and `imports_granularity` (nightly-only), so those keys are omitted.
- `unsafe` is forbidden. Tree-sitter's C code stays inside its crates.
- Do not add `todo!`, `dbg!`, or `unimplemented!`.
- Do not call a language model. Explain is Tree-sitter structure only. Syntax colors come from the grammar highlight queries on a background thread. The call diagram is the same textual caller walk, drawn as boxes at the top of Explain, including when no caller was found. The corners-out icon covers the window with Explain. The corners-in icon restores the three columns. Hide only collapses the side panel. Explain has no maximum width. Double-click selects a word and does not jump. An edge or a path-list arrow cycles call sites of the callee inside the caller. The three columns scroll separately and do not paint over each other. Explain does not list symbols in the open file. Each path row uses the same Phosphor path icon from `iconflow` (MIT). The Files tree draws a Seti UI glyph on the same line as the name (MIT, `assets/icons/seti/NOTICE`): the grammar's icon, a folder icon, or the generic file icon. Hovering a row highlights that path. A click on the hover bar is the toolbar button, not a text selection. Dragging in the diff or file view selects source text, and Ctrl/Cmd+C or the right-click Copy item copies it through egui. The hover toolbar is only for indexed definitions such as functions and types, and it includes the gap between the symbol and the bar. Ctrl or Cmd underlines only the hovered symbol that can be jumped to, including a local binding. A field or attribute name jumps to an indexed field and does not fall back to a same-named local. A call `obj.name()` still jumps to a function. The jump eases over about a quarter second. A jump that starts in the diff stays in the diff. Split mode has a draggable divider between the panes. Tabs keep separate view state and jump history. Back and Forward are each a button with a small attached menu. The menu mark is a triangle pointing down. Back's menu lists earlier views, newest first. Forward's menu lists later views, nearest first. Choosing an entry restores that view. Call path to here records that function in the tab history before a later explain jump. Opening a symbol, including Ctrl-click or Cmd-click, does the same when that view is not already current. Notes and the hunk bar stay on this machine. Do not upload a review or open a browser for a symbol doc page. Ctrl+F or Cmd+F opens find on the current diff or file and searches text already loaded. Enter and Shift+Enter move through matches. Escape closes it. Clickable navigation uses a pointing-hand cursor. Plain code text keeps the text cursor.
- Dependencies come from crates.io. Do not add libgit2, GTK, OpenSSL, or a system pkg-config requirement. `git2` is not a dependency.
- Git data comes from gitoxide (`gix`) first. The `git` binary on `PATH` (Git for Windows on Windows) runs only for a call gitoxide could not finish.
- Addresses, the file model, and the rkyv cache live in `reviewable-model` and are described in `docs/design.md`. A symbol address is `reviewable://commit/<oid>/<path>#sym/<kind>:<name>@b<byte>` (or `reviewable://worktree/<path>` for the Files tab). The cache key is `code/v1/blobs/<grammar>/<aa>/<blob-id>.rkyv`, not the path. Diagram node ids are those addresses. Resolution is still textual: the tightest scope wins, and several remaining definitions stay a candidate list instead of jumping to the nearer file. Measurements are in `docs/code-model-findings.md`. `experiments/code-model` is a separate Cargo workspace and is not part of the app.

Before handing work back:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
```

Run the app with `cargo run -- /path/to/repo`.
