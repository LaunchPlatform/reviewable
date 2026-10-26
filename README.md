# Reviewable

A small desktop app for reading a local Git diff. It is a prototype of the stack in [docs/design.md](docs/design.md): Rust, egui, and Tree-sitter. It does not talk to GitHub, GitLab, or the Amendable API, and it does not call a language model.

The Explain panel is a local structural reading of the working tree (kind, name, signature span, enclosing function). Go to definition and "Call path to here" match identifier names. They are not typechecked.

## Windows

Install these three tools, then open a new terminal so `git` and `cargo` are on `PATH`.

1. [Git for Windows](https://git-scm.com/download/win). In the installer, choose "Git from the command line and also from 3rd-party software". Git for Windows is only the fallback. The app reads the repository with [gitoxide](https://github.com/GitoxideLabs/gitoxide) first. If one call cannot be finished that way, that call uses the `git` binary.
2. [rustup](https://rustup.rs/). The Visual Studio toolchain is the one you want on Windows. This repo pins Rust 1.99.1 in `rust-toolchain.toml`. The first `cargo` command in the repo asks rustup to install that toolchain (stable is fine as the default; the pin overrides it here).
3. [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the **Desktop development with C++** workload. Tree-sitter compiles its grammars as C, and that workload provides the compiler. You do not need GTK, OpenSSL, pkg-config, or libgit2.

Then:

```bat
git clone --branch cursor/review-prototype-456b https://amendable.io/r/fangpenlin/reviewable.git
cd reviewable
cargo run -- C:\path\to\your\repo
```

`cargo run --release -- C:\path\to\your\repo` is the same app with a slower build and a faster window. A folder can also be chosen with Browse inside the app.

This prototype was built and tested on Linux (`cargo build` with the pinned toolchain). It was not run on Windows.

## Linux, macOS, or WSL with devenv

[devenv](https://devenv.sh/getting-started/) provides Rust, rustfmt, clippy, a C compiler (`cc`), pkg-config, and git. `rust-toolchain.toml` still selects 1.99.1 when the shell's cargo is rustup.

```bash
devenv shell
cargo run -- /path/to/repo
```

With [direnv](https://direnv.net/), `direnv allow` once, then `cargo run -- /path/to/repo` from the repo directory.

Without devenv, a system install of Rust 1.99.1, a C compiler, and git is enough:

```bash
cargo run -- /path/to/repo
```

## What the window does

The window is three columns. The file list, the diff or file, and Explain each scroll on their own, and nothing from one column is drawn on top of another. The center keeps a minimum width so the diff does not vanish. Explain has no maximum width, so a drag can give it the rest of the window. The left side opens on files changed by the review branch since the merge base with the base branch (usually `main` or `master`). A text diff shows +N and −N beside the path. A rename, a copy, or a binary file shows a short marker instead. The Files tab is the working tree. It skips `.git` and common build directories (`target`, `node_modules`, `dist`, `build`, `__pycache__`, `.venv`, `venv`, `.next`). The center shows the whole file immediately, with add and delete backgrounds on the changed lines. Syntax colors for Rust, Python, JavaScript, and TypeScript arrive a moment later from a Tree-sitter highlight query. Unified and Split switch the layout. In Split, a vertical line sits between the base pane and the change pane. Drag it left or right. The ratio stays while that file is open. Unified has no divider. Choosing a file from the explorer shows that working-tree file read-only. A definition jump that starts there stays in that view. A jump that starts in the diff stays in the diff, between the selected base and the review branch, and keeps Unified or Split. If that file has no changes, both panes still show the same text and the definition is highlighted.

Several tabs can be open. Each one keeps its own file or diff, branches, scroll, and selection. Back and forward apply to the current tab. Each is a button with a small attached menu. The menu mark is a triangle pointing down. Back's menu lists earlier views, newest first. Forward's menu lists later views, nearest first. Choosing an entry restores that view. Alt-click a reference to open it in a new tab. Ctrl-click or Cmd-click a file in the list to do the same. A plain click stays in the current tab. The diff keeps unchanged lines and shows a hunk bar. Click or drag the line numbers to leave a comment on this machine. The file toolbar can add a note on the whole file. The Notes list can mark a note submitted on this machine. Nothing is uploaded. Hover a block in How code reaches and that name is marked in the editor. Hover the name and the matching block is marked. Move the pointer away and both marks clear. Right-click for Copy, Call path to here, or Open definition.

The toolbar stays anchored to a function, method, type, struct, enum, class, or const item. A local `let` does not open it. The hover region is the token, the toolbar, and the gap between them, so the pointer can move onto the bar. The toolbar does not follow the pointer. Click "Call path to here" on the bar. That click does not select text. Explain pins a block diagram at the top, "How code reaches {name}". Hide only collapses the side panel. The corners-out icon covers the window with Explain, including the file list. The corners-in icon restores the three columns. Explain does not list the symbols in the open file. Boxes are that symbol and the functions whose resolved calls reach it, including `self.name(` and `Type::name(` when they resolve to that method, then one more hop. Another function with the same name is a different box. The graph uses the panel width, so names stay inside their boxes when there is room. Under the graph, each path is a row with the same path icon. Hovering a row brightens that path and dims the others. Hovering an edge brightens every path that uses that edge, in the list and in the graph, and the edge itself is drawn brighter. The → for that hop lights up in each of those rows. Clicking the edge cycles those paths one at a time, then wraps, and that path stays bright after the pointer leaves. That click also jumps to the next call site of the callee inside the caller. No callers still shows the target box. Hovering another symbol does not clear the diagram. The panel says this is a textual path, not a typechecked call graph. Drag in the unified diff, the split diff, or the file view to select source text. Shift+click extends the selection. Ctrl+C and Cmd+C copy the selected source. Ctrl+F or Cmd+F opens a find bar on the current diff or file. Typing highlights matches in the text already loaded. Enter moves to the next match and Shift+Enter moves to the previous one. Escape closes the bar. Enter and Escape go to the bar while its field has focus, or while the pointer is over the bar and no other field has focus, so Enter in the path box or a note does not move the match. The bar shows the match count, such as 2 of 14. Right-click for Copy, Call path to here, or Open definition. Copy stays disabled until a range is selected. A click without a drag places a caret and does not jump. Double-click selects the word under the pointer and does not jump. Copy uses that selection. While the hover toolbar is open, the anchored symbol stays underlined, including across the gap onto the bar. Clicking a graph box jumps to that function. A → in the path list cycles through every call of the callee inside the caller, then wraps. The next click on that arrow, or on the diagram edge, continues the cycle. The scroll eases to the call and highlights the call expression. If that click started in a diff, the call stays in the diff. Hold Ctrl or Cmd and only the symbol under the pointer is underlined, and only when that symbol can be jumped to, including a `let` binding, a parameter, or a loop variable. That symbol uses a pointing-hand cursor while the modifier is held. Graph nodes, edges, path arrows, file rows, tabs, the history menu buttons, hunk controls, line numbers, and the fullscreen controls do the same. Plain text keeps the text cursor. Releasing the modifier clears the underline. Clicking that symbol jumps to the definition. The scroll eases to the line over about a quarter second. If the line is already visible, the line pulses instead of jumping. The caret lands on the definition when that animation finishes. A variable jumps to its binding, not to a same-named function in another file. Several matches use the nearest definition and list the others in Explain.

## Checks

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
cargo test --workspace --locked
```

`--all-features` turns on `storybook`, which builds the component stories and the test that paints every story. The second `cargo test` checks the default build without them.

## Storybook

The storybook draws each component alone, with no repository and no review window:

```bash
cargo run --features storybook --bin storybook
```

The stories live in `src/ui/stories/`. [docs/ui-components.md](docs/ui-components.md) explains how to add one.
