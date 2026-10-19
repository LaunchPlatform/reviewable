# Reviewable

18 October 2026. This is the first design note. Later work will extend this file.

## Purpose

Reviewable is a cross-platform app for software developers who spend a large part of their day reviewing code. The aim is to make that review many times easier, by combining modern code analytics with LLM-powered reasoning and explanation.

## Core ideas

We believe code review should be the center of AI-assisted programming in the future.

The whole app serves one purpose: make a review very easy to perform, and make it very easy to give feedback to the agent.

An LLM is powerful, and we still do not hand it code-structure analysis by default. We parse the code and run static analysis to build diagrams, graphs, and the other structure the review needs. We ask an LLM for that only when the programmatic route has hit its limit. A program is cheaper, and it gives the same result every time.

## Where the code comes from

A plain Git repository on the local machine is enough. Reviewable has to be useful with Git and a working tree, and with nothing else installed.

Amendable, GitHub, GitLab, and other forges are integrations we expect to add when a workflow needs them. They are optional. A review session can run without an account on any of them.

## Stack

We plan to write Reviewable in [Rust](https://www.rust-lang.org/). The notes below are the libraries and tools we want at the start. Versions are a snapshot from 18 October 2026, so the lockfile can move forward without rewriting this section.

### Interface

[egui](https://github.com/emilk/egui) is the GUI, with [eframe](https://docs.rs/eframe) as the application shell. eframe 0.37 targets Linux, macOS, Windows, and the web from one UI. Desktop comes first, because the baseline is a local checkout. The web build can share the same UI later.

egui is an immediate-mode toolkit. Forms, panels, and diffs fit it well. A full code surface, with gutters, selections, and large files, will be a custom widget on top of egui. That is the usual way editors are built with it.

### Parsing

[Tree-sitter](https://tree-sitter.github.io/tree-sitter/) parses source into an incremental syntax tree. The Rust bindings are the [`tree-sitter`](https://docs.rs/tree-sitter) crate (0.27.1), and each language is its own grammar crate.

We use the tree for structure: which function changed, where a comment sits, what to highlight, and what context to hand an LLM. Tree-sitter is a parser. Typechecking and compilation, when we want them, are a separate step.

### Text layout

[Parley](https://github.com/linebender/parley) (0.12) is Linebender's rich-text layout library. It shapes text, breaks lines, and handles bidirectional text, and it exposes positioned glyph runs. egui already lays out its own text, so we take a Parley dependency when a review surface needs layout egui does not provide, such as complex scripts or caret metrics we have to control ourselves. Drawing Parley output inside egui means a custom painter. Until a screen needs that, egui's text layout is the one we use.

## Making the code easy to change with an assistant

The codebase should be modern Rust, with lints and checks that an assistant can run and that fail the same way in CI. A short, deterministic gate is the point. A warning that would fail a pull request should fail on the machine that wrote the code.

Current stable Rust is [1.99.1](https://blog.rust-lang.org/2026/10/15/Rust-1.99.1/) (15 October 2026). We use [edition 2024](https://doc.rust-lang.org/edition-guide/rust-2024/index.html).

### Toolchain

Pin the compiler in `rust-toolchain.toml` so a laptop, an assistant, and CI compile with the same rustc, Clippy, and rustfmt:

```toml
[toolchain]
channel = "1.99.1"
profile = "minimal"
components = ["clippy", "rustfmt"]
```

Bump the pin in its own change when we want a newer stable. A floating `stable` channel lets Clippy failures show up overnight.

One Cargo workspace from the first crate, even while it is a single package. Edition, `rust-version`, and lints live on the workspace, and every package sets `lints.workspace = true`. The package and the binary are both named `reviewable`. This is an application, so `Cargo.lock` is committed.

`rust-version` matches the pinned toolchain. eframe 0.37's minimum supported Rust is 1.95, which 1.99.1 already satisfies.

### Lints

[Clippy](https://doc.rust-lang.org/clippy/) and rustc lints are the policy. CI runs:

```bash
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
```

`--locked` keeps the linter on the committed graph. `-D warnings` means a warning fails the build. We turn a lint on when it encodes an invariant we want. The `restriction` group stays off. `pedantic` stays off until a specific lint has earned a place. A noisy baseline trains people and assistants to silence lints.

Starting workspace lints:

```toml
[workspace.lints.rust]
unsafe_code = "forbid"

[workspace.lints.clippy]
dbg_macro = "deny"
todo = "deny"
unimplemented = "deny"
```

`unsafe_code = "forbid"` applies to our crates. Tree-sitter's C bindings stay inside the `tree-sitter` crate. Our code calls the safe wrappers.

`dbg!`, `todo!`, and `unimplemented!` are denied so a stub cannot merge. When a lint exception is real, use [`#[expect]`](https://doc.rust-lang.org/reference/attributes/diagnostics.html#the-expect-attribute) with a `reason`, on the smallest item that needs it.

`unwrap` on a fallible path should be rare. Domain errors use [`thiserror`](https://docs.rs/thiserror). A GUI handler reports the error in the UI. Panics are for broken invariants.

[rust-analyzer](https://rust-analyzer.github.io/) checks with Clippy (`rust-analyzer.check.command = "clippy"`) so the editor shows the same findings CI will deny.

### Formatting

[rustfmt](https://rust-lang.github.io/rustfmt/) uses the edition 2024 style. `rustfmt.toml` records the style choices we care about:

```toml
style_edition = "2024"
edition = "2024"
newline_style = "Unix"
group_imports = "StdExternalCrate"
imports_granularity = "Module"
```

CI runs `cargo fmt --all -- --check`.

[Taplo](https://taplo.tamasfe.dev/) formats `Cargo.toml` and other TOML the same way.

### Supply chain

[`cargo-deny`](https://embarkstudios.github.io/cargo-deny/) 0.20 is the dependency gate. One `cargo deny check` covers [RustSec](https://rustsec.org/) advisories, yanked crates, licenses, duplicate versions, and which registries and Git remotes are allowed.

Starting policy:

- Advisories fail the build. `yanked = "deny"`. An ignore entry names the advisory or yanked version and says why.
- Licenses are an allow list. The list starts with MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-2-Clause, BSD-3-Clause, ISC, Unicode-3.0, Unicode-DFS-2016, and Zlib. Those cover Rust, egui, and the text stack. A new license is added in `deny.toml` together with the crate that needs it.
- Wildcard version requirements are denied. Duplicate versions warn. wgpu and egui graphs often carry two copies for a while, and a warning stays visible without blocking the first build.
- Unknown registries and unknown Git sources are denied. crates.io is the allowed registry. A Git dependency needs an explicit `allow-git` entry.

`cargo-deny` is installed at a pinned version in CI (`0.20.2` as of this note) so the check does not float.

Cargo's minimum publish age (`registry.global-min-publish-age`) is still a nightly feature as of Rust 1.99 (`-Zmin-publish-age`, [RFC 3923](https://rust-lang.github.io/rfcs/3923-cargo-min-publish-age.html)). When it reaches stable, we set it to about a week so a just-published crate is not resolved on its own. Until then, the deny rules above are the control we run.

### Tests and the extra checks

Behavior tests use the standard test gate from the first commit:

```bash
cargo test --workspace --all-features --locked
```

[cargo-nextest](https://nexte.st/) becomes the runner once the suite is large enough that its output and process model matter.

These are worth adding once there is code to check, and they are not required to open the repository:

- [`typos`](https://github.com/crate-ci/typos) for identifiers, comments, and docs.
- [`cargo-machete`](https://github.com/bnjbvr/cargo-machete) for dependencies nothing references.
- [`cargo-llvm-cov`](https://github.com/taiki-e/cargo-llvm-cov) when there is behavior worth a coverage number.
- [`bacon`](https://dystroy.org/bacon/) as a local watcher. It stays off CI.

The gate an assistant runs before handing work back is:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
cargo deny check
```

### Agent guide

A root [`AGENTS.md`](https://agents.md/) states the same rules in the place assistants read first: edition 2024, forbid unsafe, no `todo!`, `dbg!`, or `unimplemented!`, crates.io only unless `deny.toml` allows a Git source, and run the gate above. The file points at this design note for product intent.

Public items get rustdoc when they are part of a stable API inside the workspace. Private GUI functions can stay undocumented.

### Shape of the code

Modules stay small enough that an assistant can hold one of them in context. Parse results, Git state, and UI rendering keep separate types. Newtypes wrap identifiers such as paths, commit ids, and review comments, so a string from one domain cannot be passed as another.

Features start few. `--all-features` in CI matches the real build while the feature set is small. If features become mutually exclusive, we add a [`cargo-hack`](https://github.com/taiki-e/cargo-hack) matrix for the combinations we ship.

## Still open

These are still open:

- Which analyses count as code analytics, and how a result is shown next to a diff.
- Where the LLM runs, what context it sees, and how an explanation is attached to a line or a comment.
- How Amendable, GitHub, and GitLab show up in the UI once a local repository path works.
- Packaging and updates for Linux, macOS, and Windows.

Git reads go through [`gix`](https://github.com/GitoxideLabs/gitoxide) (gitoxide, MIT OR Apache-2.0). The system `git` binary runs only for a call gitoxide could not finish. On Windows that binary is Git for Windows. `git2` and libgit2 are not dependencies.

## Prototype

The desktop shell opens a repository with gitoxide, then asks it for branches, the default branch, the merge base, one file's diff, and file contents at a commit. If one of those calls fails, that call uses the system `git` binary. The diff header says so only when that fallback ran.

The window is three columns. The file list, the center diff or file, and Explain each scroll on their own. A minimum width on the center keeps the diff from vanishing. Explain has no maximum width. The corners-out icon covers that whole area with Explain, including the file list. The corners-in icon restores the three columns. Hide only collapses the side panel.

Tree-sitter (Rust, Python, JavaScript, and TypeScript) builds a name index of definitions in the working tree. The same grammars' highlight queries color the diff after the plain text is already on screen. Go to definition matches an identifier to those names. A local binding wins over a same-named function in another file. A name the grammar treats as a field or attribute does not use that binding. It resolves to a struct, enum, class, or property field, preferring the same file and listing the others. If no field is indexed, that click does not jump. A value use of the name still jumps to the local. A call written `obj.name()` still jumps to a function and skips the local. Holding Ctrl or Cmd underlines only the symbol under the pointer, and only when that symbol can be jumped to. The hover toolbar is only for a function, method, type, struct, enum, class, or const item. "Call path to here" finds functions whose body text contains the call, including `self.name(` and `Type::name(`, then one more hop, and draws that walk as boxes and arrows at the top of Explain. The fullscreen icon gives that panel the whole column area so the boxes and the path list fit. Each path row starts with the same path icon. Hovering a row brightens that path. A name with no caller still draws the target box. Hide collapses the panel. Explain does not list every symbol in the open file. The hover toolbar stays up across the gap between the symbol and the bar. A click on the bar is not a text selection. Double-click selects the word under the pointer and does not jump. While the toolbar is open, the anchored symbol stays underlined, including across the gap. Clicking a box jumps to that function. Clicking an edge, or a → in the path list, cycles through the call sites of the callee inside the caller, then wraps. The next click on either control continues that cycle, and a diff stays a diff. The diff keeps every line of the file. Changed lines are highlighted in place, and a newly added file is all additions. The unified diff, the split diff, and the read-only file view select a source range. In Split, a vertical line between the panes can be dragged, and the ratio stays while that file is open. Dragging the line does not select text. Unified has no divider. Ctrl+C, Cmd+C, and the right-click Copy item copy that range. Ctrl+F or Cmd+F opens a find bar on that diff or file. The query highlights matches in the text already loaded. Enter moves to the next match, Shift+Enter moves to the previous match, and Escape closes the bar. A jump eases to the definition line, or pulses the line when it is already visible, and leaves the caret on the definition. A jump that starts in the diff opens the target as a diff of the selected base and the review branch, in the current Unified or Split layout. An unchanged file still shows both panes. A jump that starts in the plain file view stays there. Both the jump and the call path are textual. They are not typechecked. The Explain panel says so. It does not call a language model.

More than one tab can be open. Each tab keeps its own file or diff, branch pair, scroll, and selection. A plain click stays in the current tab. Alt-click on a reference opens that definition in a new tab. Ctrl-click or Cmd-click on a file in the file list does the same for that file. Each tab has back and forward buttons. The mouse back button and Alt+Left go back in that tab. Right-click can Copy, open the call path, or open the definition.

A changed file keeps its unchanged lines. A bar above the diff lists the hunks and moves to the next or previous one. The line-number margin opens a comment for that line. Dragging across the numbers selects a range. The box can be marked as a question. The file toolbar can add a note on the whole file. Notes stay in a list on this machine, and marking one submitted does not upload it. Hovering a block in How code reaches highlights that name in the editor. Hovering the name highlights the matching block. Moving the pointer away clears both.

Ctrl-click or Cmd-click still jumps to a local definition when one exists. While Ctrl or Cmd is held, a symbol that can be jumped to uses a pointing-hand cursor. Graph nodes, edges, path arrows, file rows, tabs, hunk controls, line numbers, and the fullscreen controls do the same. Plain text keeps the text cursor. It does not open a browser for a third-party or standard-library name, because no doc page is known. The app does not call a language model, and it does not submit a review to a host.

egui lays out the text. Parley is not a dependency of this shell.

`cargo-deny`, nextest, typos, and coverage are not wired up yet. The gate for this prototype is fmt, clippy, and `cargo test`.

## Full context

The diff does not hide unchanged lines. Reviewing code needs the whole file. This is not a text adventure, where the surroundings are revealed a screen at a time. Context is too important to collapse. Changed lines are highlighted inside that full context. The diff loaded for a changed file keeps those unchanged lines.

## Later

The shell from this list is in the prototype. Each tab is a viewing context, closer to a browser tab than to a traditional IDE text tab. Alt-click opens a reference in a new tab. Ctrl-click or Cmd-click on a file opens that file in a new tab. A plain click stays in the current tab. Back and forward are per tab, including the mouse back button. The hunk bar, the line-number comments, the file note, and the local list are in the window. Marking a note submitted keeps it on this machine.

These parts are not in the prototype. The context menu does not ask a language model. Review notes are not uploaded to GitHub, GitLab, or Amendable. Cmd-click or Ctrl-click on a third-party or standard-library symbol does not open a doc page. How a symbol would map to a doc page is still an open question, and the app does not invent that index.

## Selection and comments

This is not built yet. The UI module split has landed, and this is the next piece after that, not part of the split.

When the selection covers more than one line, the highlight fills the whole width of each of those lines, not only the glyphs.

The comment editor sits in the text view, directly under the selected lines. It is not a floating window. A line-number click or a drag across line numbers opens that embedded editor for the line or the range.

## Which side is parsed

This is not built yet. It is the rule for a later restructure of parsing and addressing.

Parsing and jumps have a side. In the unified view the side is the file after the edit. The symbol index, the call graph, and jumps address that text. Deleted lines are not addresses there. A call-path node must not open removed code.

In the split view the base pane is the before side and the change pane is the after side. A hit in a pane uses that pane's text.

## MCP and skills

None of this is in the prototype. The app should offer a feature-rich [MCP](https://modelcontextprotocol.io/) server so an agent from the connected upstream LLM provider can query almost anything it needs. The agent should not have to parse the code symbol by symbol or token by token.

The hover toolbar, the text-selection menu, and the line-selection menu should include skill buttons. The examples named so far are wait-what, which explains what is going on, and drawing a sequence diagram, plus other common LLM-backed skills for understanding how the code works.

Skills are customizable in settings. A user can define their own skill. The skill has a template that inserts the selected code, and the LLM answers the question or draws the diagram from that.
