# Agent notes

Reviewable is a desktop prototype. Product intent lives in [docs/design.md](docs/design.md). This tree is only the local review shell.

- Edition 2024. The compiler pin is `rust-toolchain.toml` (1.99.1), with clippy and rustfmt.
- `rustfmt.toml` sets `style_edition`, `edition`, and `newline_style`. Stable rustfmt 1.99.1 rejects `group_imports` and `imports_granularity` (nightly-only), so those keys are omitted.
- `unsafe` is forbidden. Tree-sitter's C code stays inside its crates.
- Do not add `todo!`, `dbg!`, or `unimplemented!`.
- Do not call a language model. Explain is Tree-sitter structure only. Syntax colors come from the grammar highlight queries on a background thread. The call diagram is the same textual caller walk, drawn as boxes at the top of Explain, including when no caller was found. A click on the hover bar is the toolbar button, not a text selection. Dragging in the diff or file view selects source text. The hover toolbar is only for indexed definitions such as functions and types, and it includes the gap between the symbol and the bar. Ctrl or Cmd underlines names that can be jumped to, including local bindings.
- Dependencies come from crates.io. Do not add libgit2, GTK, OpenSSL, or a system pkg-config requirement.
- Git data comes from the `git` binary on `PATH` (Git for Windows on Windows).

Before handing work back:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
```

Run the app with `cargo run -- /path/to/repo`.
