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

[GitHub account connection](github.md) is optional. Amendable and GitLab are planned. A review session can run without an account on any of them.

## Stack

We plan to write Reviewable in [Rust](https://www.rust-lang.org/). The notes below are the libraries and tools we want at the start. Versions are a snapshot from 18 October 2026, so the lockfile can move forward without rewriting this section.

### Interface

[egui](https://github.com/emilk/egui) is the GUI, with [eframe](https://docs.rs/eframe) as the application shell. eframe 0.37 targets Linux, macOS, Windows, and the web from one UI. Desktop comes first, because the baseline is a local checkout. The web build can share the same UI later.

egui is an immediate-mode toolkit. Forms, panels, and diffs fit it well. A full code surface, with gutters, selections, and large files, will be a custom widget on top of egui. That is the usual way editors are built with it.

### Parsing

[Tree-sitter](https://tree-sitter.github.io/tree-sitter/) parses source into an incremental syntax tree. The Rust bindings are the [`tree-sitter`](https://docs.rs/tree-sitter) crate (0.27.1), and each language is its own grammar crate.

We use the tree for structure: which function changed, where a comment sits, what to highlight, and what context to hand an LLM. Tree-sitter is a parser. Typechecking and compilation, when we want them, are a separate step.

The syntax tree is the input to a processing step. Addresses, the higher-level model, and the on-disk cache are specified in Addresses and the code model. That step turns the tree into the model the UI queries. It is not built yet.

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

`--locked` keeps the linter on the committed graph. `-D warnings` means a warning fails the build. We turn a lint on when it encodes an invariant we want. The `restriction` group stays off. `pedantic` is enabled with exceptions in `Cargo.toml`. Clippy flags functions over 150 lines. Keep cohesive code together and explain any local exception. A noisy baseline trains people and assistants to silence lints.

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

The desktop shell opens a repository with gitoxide, then asks it for branches, the default branch, the merge base, one file's diff, and file contents at a commit. The branch list is the local branches plus every remote-tracking branch (`origin/feature`, `upstream/topic`, and the same for any other remote). Each remote's `HEAD` pointer is omitted. Those names are left-aligned. A remote-tracking branch draws an icon: the GitHub mark when that remote's fetch URL is GitHub, and a cloud for any other host. The same icon is drawn on that branch's label in the commit list. The default stays the local branch `origin/HEAD` names when that branch exists, and otherwise uses the remote-tracking branch. If one of those calls fails, that call uses the system `git` binary. The diff header says so only when that fallback ran.

Choose Inspect on the tool rail to open the Inspection panel for Call paths and References. Choose AI to open chats in the AI panel. Hover over either title bar to reveal the grip and panel controls. Click the active icon or the panel’s × to close it. Closing the last panel leaves both icons in place. Dragging the only visible panel highlights the whole tool dock and leaves the other panel hidden. Drag the hidden tool’s icon above or below the open panel to stack them. Drag a title, dotted grip or icon to reorder a stack. Drag the divider to adjust their heights. Closing a panel keeps its inspection or chat draft available.

Expand fills the main window with the chosen panel. Restore brings back the previous stack order and divider position. Detached windows stay open.

Use the arrow pointing out of a square to open Inspection or AI in its own window. Both can be open at once. Click the corresponding tool rail button to focus a detached window. Hover over the detached panel’s title bar and click the inward arrow to dock it again. Closing the native window also docks the panel. When both return to the tool dock they keep their previous stacking order and height split.

The navigation sidebar, document area and tool dock scroll independently. A minimum document width keeps the diff visible. The tool dock has no maximum width. Expand and Hide are in the upper right corner, and Hide is an icon. In a diff, Call paths and References each keep two panes. Hovering over code leaves the selected tab and its contents intact. In Split, the right display pane shows After and the left shows Before. In Unified, additions and context lines belong to After. Deleted lines belong to Before. A click updates only the corresponding inspection. Expand shows Before on the left and After on the right. A symbol is green when this commit added it, red when this commit deleted it, and amber when it is on both sides and a line inside it changed. An unchanged symbol keeps the normal text color. Those colors come from the diff hunks. A name on an added line is not enough to call the symbol new. Clicking a link in the expanded frame leaves that split, jumps to the target, and shows the target in the stacked panes. The corners-in icon restores the workspace. Hide closes the selected panel. The rail remains available when both panels are hidden.

Tree-sitter builds separate indexes for the displayed revisions. The Files tab uses the working tree. See [revision indexing](revision-indexing.md) for source selection, language providers and cache ownership. The same grammars' highlight queries color the diff after the plain text is already on screen. Go to definition matches an identifier to those names. A local binding wins over a same-named function in another file. A name the grammar treats as a field or attribute does not use that binding. It resolves to a struct, enum, class, or property field, preferring the same file and listing the others. If no field is indexed, that click does not jump. One indexed field of that name is the jump, including a field declared in another file. Several fields that share the name stay a candidate list, and that click does not jump. A value use of the name still jumps to the local. A call written `obj.name()` jumps only when that call resolves to one function address. An unknown receiver does not jump to a different function that uses the same name. Holding Ctrl or Cmd underlines only the symbol under the pointer, and only when that symbol can be jumped to. The hover toolbar offers Definition when Ctrl/Cmd-click can jump to a unique target. It opens that definition in the current tab. The toolbar also offers Call path to here for a function and References for any name that resolves to one symbol, including a local, a field, a const, a type, and a function. "Call path to here" follows calls that resolved to that symbol's address, including `self.name(` and `Type::name(` when they resolve to that method, and a function passed by value when that use resolves to the same address, then one more hop. That walk is drawn in the Call paths tab for the side it came from. After fills the upper inspection pane and Before fills the lower pane. A second call path fills the other pane and leaves the first graph in place. A later call path on the same side replaces only that graph. References lists uses of the symbol in its own tab and preserves the call path on that side. A binding, a field, or a const marks each use with a read or write icon. The use is drawn in the file's syntax colors. The files are a tree, and the uses sit under the file. A use in another file is included when the repository has one field, one const, or one type of that name. A type mention stays with a type. Opening the list does not move the editor. The list starts with the symbol name followed by “defined at” and a link to the file and line. The link underlines on hover. Clicking it jumps to the definition. A row click jumps to that use and selects the name. Expand shows each side's graph in its column. A direct call is a solid arrow. A function passed by value is a dashed arrow. The edge stores that kind. The drawing does not guess it from the name. The fullscreen icon gives that panel the whole tool dock area for the file map. Each file and its outgoing calls share a color based on the nearest caller in the file. Green marks the target. Hover a call to preview routes through it. Click a curve to pin its route or a numbered marker to focus that step. Both leave the editor in place. Click an unambiguous highlighted source line to pin the route and open the next call site in the editor. In expanded Inspection a single click on that line reveals the editor after the double-click interval. A double-click keeps the map expanded and zooms instead. A single pulse travels along the numbered route in call order while alternatives stay highlighted. Route cycles through alternatives. Double-clicking a line zooms to its opposite endpoint. Right-click a function on the map or in the route strip to open its definition, focus it or set it as the new target. A name with no caller still draws the target box. Hide collapses the panel. Inspection does not list every symbol in the open file. The hover toolbar stays up across the gap between the symbol and the bar. A click on the bar is not a text selection. Double-click selects the word under the pointer and does not jump. While the toolbar is open, the anchored symbol stays underlined, including across the gap. Clicking a function in the route strip opens its definition. Each arrow between functions cycles through the corresponding call sites in the editor. A diff stays a diff. The diff keeps every line of the file. Changed lines are highlighted in place, and a newly added file is all additions. The unified diff, the split diff, and the read-only file view select a source range. In Split, a vertical line between the panes can be dragged, and the ratio stays while that file is open. Dragging the line does not select text. Unified has no divider. Ctrl+C, Cmd+C, and the right-click Copy item copy that range. Ctrl+F or Cmd+F opens a find bar on that diff or file. The query highlights matches in the text already loaded. Enter moves to the next match, Shift+Enter moves to the previous match, and Escape closes the bar. A jump eases to the definition line, or pulses the line when it is already visible, and leaves the caret on the definition. A jump that starts in the diff opens the target as a diff of the selected base and the review branch, in the current Unified or Split layout. An unchanged file still shows both panes. A jump that starts in the plain file view stays there. Both the jump and the call path follow the symbol address. They are not typechecked. Inspection does not call a language model. Diagram node ids are symbol addresses from Addresses and the code model. The visible label is the name.

More than one tab can be open. Each tab keeps its own file or diff, branch pair, scroll, and selection. Middle-clicking a tab closes it without first selecting it. Ctrl+W or Cmd+W closes the current tab, including while a text field is focused. An open menu closes with the tab. The last tab stays open. The folder picker keeps the key. A plain click stays in the current tab. Alt-click on a reference opens that definition in a new tab. Ctrl-click or Cmd-click on a file in the file list does the same for that file. Back and Forward appear beside the file path or directly below the tabs on pages without a file toolbar. Right-click either arrow for that tab’s history. Back's menu lists earlier views, newest first. Forward's menu lists later views, nearest first. Choosing an entry restores that view. Call path to here records that function in the tab history first, so a later click in Inspection can still return to it. Opening a symbol records that visit the same way when it is not already the current entry. Ctrl-click or Cmd-click on a symbol does that for the definition it opens. The mouse back button and Alt+Left still step back one view. Right-click can Copy, open the call path, list references, or open the definition. References does not record a visit until a row is opened.

A changed file keeps its unchanged lines. A bar above the diff lists the hunks and moves to the next or previous one. Hovering over a changed line number marks the first and last lines of the hunk on that side. The toolbar sits above the first changed line, or at the top of the visible code if space is limited. Ask AI and Comment open a draft for that range. Dragging selects only the lines crossed. Selecting line numbers opens an inline annotation card below the selected range across the full editor width. In Split, the line label and minimap marker identify the side. The review input supports pending and immediate comments and replies. Shift+Enter adds to the pending GitHub review. Ctrl+Enter or Cmd+Enter on macOS publishes the comment or reply immediately. Discarding a nonempty draft requires confirmation. New line annotations open in Ask AI when a configured model is available. The window remembers the last mode you chose across tabs. If no model is available, the card opens in Review comment. In Zen, clicking a line number or dragging across line numbers opens the card on release. Keyboard selection starts without a card. Tab selects Ask AI and then Review comment. Shift+Tab cycles in reverse. Both modes share the draft and its undo history. In Ask AI, Enter or Ctrl/Cmd+Enter sends the question to the active local chat or creates one. Shift+Enter inserts a line break. The toolbar opens a whole-file composer above the first source line. The line composer attaches to the selected range and side. Each response keeps its message identity, source revision and conversation when the user navigates away. The underlined model returns to the message. A source link returns to the code. Dismissed annotations stay in history and require an explicit restore on a matching source. GitHub stores pending comments and publishes them with the verdict chosen on the PR’s Review tab. Direct comments publish immediately. The PR worker sends each request and reloads the review after success. Hovering a block in Call paths highlights that name in the editor. Hovering the name highlights the matching block. Moving the pointer away clears both.

Ctrl-click or Cmd-click still jumps to a local definition when one exists. While Ctrl or Cmd is held, a symbol that can be jumped to uses a pointing-hand cursor. Graph nodes, edges, path arrows, file rows, tabs, the history menu buttons, hunk controls, line numbers, and the fullscreen controls do the same. Plain text keeps the text cursor. It does not open a browser for a third-party or standard-library name, because no doc page is known. Ask AI defaults to simulation. Send and Retry queue questions in order within each chat. Follow-ups include recent completed turns from the same chat and repository. Whole diffs use the After file or the Before file for a deletion. If no matching source is available, the agent gets the question alone and can ask for context. The AI models page manages destinations and credentials separately from GitHub access.

The status bar and Zen overlay show project preparation, symbol indexing and Rust analysis as each stage runs, even with no name under the pointer. The hover toolbar shows the same stages for trusted Rust code. Local projects start at symbol indexing. **Syntax only** means type inference is disabled or unavailable. **Inferring type…** means rust-analyzer is looking up the hovered name. After trusted Rust analysis, hover over a name in a file or on the After side of a diff to see its signature. Click an underlined type to open its declaration, including a type inside a generic. **Definition** follows the name itself. **Type definition** follows its primary type, also available with Ctrl+Shift+click or Cmd+Shift+click. Reviewable opens installed Cargo registry and Rust standard library sources in separate read-only tabs. If rust-analyzer cannot resolve a type to available source, the signature stays plain for that type.

egui lays out the text. Parley is not a dependency of this shell.

`deny.toml` holds the supply chain policy above, with per-crate license exceptions and named advisory ignores. Nextest, typos, and coverage are not wired up yet. The gate for this prototype is fmt, clippy, `cargo test`, and `cargo deny check`.

## Full context

The diff does not hide unchanged lines. Reviewing code needs the whole file. This is not a text adventure, where the surroundings are revealed a screen at a time. Context is too important to collapse. Changed lines are highlighted inside that full context. The diff loaded for a changed file keeps those unchanged lines.

## Later

The shell from this list is in the prototype. Each tab is a viewing context, closer to a browser tab than to a traditional IDE text tab. Alt-click opens a reference in a new tab. Ctrl-click or Cmd-click on a file opens that file in a new tab. A plain click stays in the current tab. Ctrl+W or Cmd+W closes the current tab. The last tab stays open. Back and forward are per tab, including the mouse back button. Back's context menu jumps to an earlier view in that tab. Forward's context menu jumps to a later view. Prev hunk and Next hunk above the changed files move across file boundaries. The line-number comments, the file note, and the local list are in the window. Marking a note submitted keeps it on this machine.

These parts are not in the prototype. The context menu does not ask a language model. Starting or submitting a pending GitHub review requires an open GitHub PR. Direct discussion stays available after merge or closure when GitHub permits it. Cmd-click or Ctrl-click on a third-party or standard-library symbol does not open a doc page. How a symbol would map to a doc page is still an open question, and the app does not invent that index.

## Selection and comments

The comment block is in the prototype.

When the selection covers more than one line, the highlight fills the whole width of each of those lines, not only the glyphs.

The comment editor is a block in the text view, directly under the end line of the selection. A line-number click or a drag across line numbers opens that block for the line or the range. In a split diff the block stays in the pane that was selected. The anchor stored for that line or range is an address from Addresses and the code model. A unified diff omits pure deletion rows, and the block stays on the row that still carries that line.

## Addresses and the code model

19 October 2026. The processor, the addresses, and the cache are in the `reviewable-model` crate. The window resolves those addresses when it jumps, and a diagram node id is the symbol address. The row layout was measured on public repositories. The results and the archive those measurements suggest are in [Code model findings](code-model-findings.md).

Everything a person or an agent can open has one address. A file, a line, a character range, a function, a nested function, a variable, a type, and a reference each have an address that no other object shares. Viewing a file is opening its address. A button, a Cmd-click or Ctrl-click, a graph node, a hunk, and a comment anchor all open an address. The UI and the MCP tools use that same URL. The line, the column, and the byte range are fields on the object the URL resolves to, so the view can scroll and select.

### The URL

The scheme is `reviewable`. The commit id in the URL is the full [Git object id](https://git-scm.com/book/en/v2/Git-Internals-Git-Objects), lowercase hex, SHA-1 or SHA-256, whichever the repository uses. Examples below shorten that id with `...`. A real address never does.

```text
reviewable://commit/<oid>/<path>
reviewable://commit/<oid>/<path>#L<line>
reviewable://commit/<oid>/<path>#L<line>C<col>-L<line>C<col>
reviewable://commit/<oid>/<path>#sym/<segment>/<segment>
reviewable://commit/<oid>/<path>#ref@b<start>-b<end>
reviewable://worktree/<path>
```

`<path>` is the path in that commit's tree. Components are separated by `/`. The path is percent-encoded as in [RFC 3986](https://www.rfc-editor.org/rfc/rfc3986). `/` between components stays `/`. A space, a `#`, a `%`, and bytes that are not ASCII are encoded. There is no leading slash, and no `.` or `..` component.

Lines and columns are 1-based. A range ends on an exclusive column. Byte offsets are 0-based indexes into the Git blob. `@b0` is the first byte. The decimal integers have no leading zeros.

A symbol segment is `<kind>:<name>@b<start>`. The chain runs from the outermost definition down to the symbol. `@b` is the first byte of that definition's name. A name occupies its own span, including each name in a pattern such as `let (left, right)`. An unnamed definition uses the first byte of its expression. The chain is the identity. A name byte can belong to more than one symbol. An unparenthesized JavaScript arrow starts on its parameter, so the closure and the parameter share `@b` and differ by kind, name, and parent. The findings measured two such pairs in one TypeScript repository and none in the other seven, and every full address in those repositories was unique. Opening an address matches the chain against the symbols at that byte.

The symbol stores a syntax span and a scope end. The syntax span may begin earlier than the name (`fn`, `class`) and runs through the end of the body. A binding's syntax span is its name. Its scope runs through the end of the block, and the next binding's scope overlaps it. Opening the address scrolls to the name. Enclosure and the line index use the syntax span. Name resolution uses the scope. Every parent segment has to name the real parent. A URL with the right byte and the wrong parent does not resolve.

The starting kinds are `fn`, `class`, `struct`, `enum`, `union`, `trait`, `impl`, `type`, `iface`, `mod`, `const`, `field`, `var`, and `macro`. The name is the identifier the UI shows, percent-encoded. An impl uses the type name, or `Trait for Type` when it implements a trait. A definition the language leaves unnamed uses `_`. The model can store a finer role for display, such as method, parameter, or closure. The address kind stays in this list. A new kind arrives with the processor change that emits it, and that change bumps the format version below.

`var` is a parameter, a local, or a loop variable. An item-level constant is `const`. A constant inside a function is `var`, which matches the prototype treating that binding as a local. The model still records the narrower role.

A reference address names the use, and the definition has its own address. Cmd-click and Ctrl-click open the target symbol. A call-site row, a route arrow or a comment about that use opens the reference address. The reference's end byte is exclusive.

This file, with the byte offsets of that exact text:

```rust
fn parse(src: &str) {
    let name = "x";
    fn inner() {
        let name = "y";
    }
}
```

- The file is `reviewable://commit/f123dc45.../src/main.rs`.
- Line 2 is `reviewable://commit/f123dc45.../src/main.rs#L2`.
- The outer token `name` is `reviewable://commit/f123dc45.../src/main.rs#L2C9-L2C13`.
- `parse` is `reviewable://commit/f123dc45.../src/main.rs#sym/fn:parse@b3`.
- The outer `name` binding is `reviewable://commit/f123dc45.../src/main.rs#sym/fn:parse@b3/var:name@b30`.
- `inner` is `reviewable://commit/f123dc45.../src/main.rs#sym/fn:parse@b3/fn:inner@b49`.
- The inner `name` binding is `reviewable://commit/f123dc45.../src/main.rs#sym/fn:parse@b3/fn:inner@b49/var:name@b71`.

The two `name` bindings share a parent function and differ by `@b`.

The commit id locates the object in any clone that has that commit. The URL leaves out the working tree's path on disk. The window resolves an address in the repository it has open. When that repository does not contain the commit, the open fails in the UI.

`reviewable://worktree/<path>` addresses the Files tab and unsaved bytes. That URL is the exception to immutability. The cache key under it is still a blob id, described below.

### Which commit a view uses

The unified diff has one perspective: the commit after the change. Every address opened from that view uses that commit. Deleted lines are drawn, and they have no address in this view. A call-path node opens a symbol in the after commit, so it stays on code that exists there.

The split diff has two perspectives. The left pane is the commit before the change. The right pane is the commit after the change. A hit in a pane opens an address in that pane's commit. A line the after commit deleted can be addressed from the left pane. A rename uses the path stored in each commit. The before and after commits are the pair the review has already selected.

### The model

Tree-sitter stays the parser. The syntax tree is too low level for the questions the review UI asks: which functions and classes are in this file, which nested functions and variables a function contains, which references a symbol has, and which symbol or reference sits at a line or a byte. The processing job walks the tree once, emits the model below, and drops the tree. The archive holds the model.

The model supports navigation. Resolution is still textual, as in the prototype. Same-file resolution uses scope inside that file. Cross-file resolution matches names across the commit's tree. A reference keeps a target slot that a later typechecker can fill. The URL scheme stays as it is when that slot starts carrying a typed target.

One file model is one blob read with one grammar. It contains:

- A pool of distinct names.
- A symbol table. Each symbol stores a kind, a display role, a name id, a parent id, the name byte, the syntax span, the scope start and end, and the signature’s end byte. Each row takes 36 bytes. Rust conditional bindings become visible after the initializer and stay visible through the successful branch. Line and column are recovered from the newline table and the blob.
- A reference table for `call`, `type`, and `import`. Each reference stores an origin symbol, a name id, the kind, the byte range, and the same-file symbol that scope resolved, when it resolved one. A read or a write is resolved from the token under the cursor and the symbol table.
- The symbol ids sorted by name id, for a name lookup inside the file.
- The symbol ids ordered by name byte. Several symbols may share a byte, and the chain selects one.
- The symbol ids ordered by syntax span start, and by span end when two spans start together, with the inner span later in that order.
- A newline table: the byte offset of each line.
- A line index: one symbol id per source line, the tightest syntax span covering that line. A binding covers its name, so a gutter click on a later line resolves to the enclosing function or type.
- Caller slices and callee slices for each function, filled from `call` and `value` references that resolved inside the file. A function passed by value stays a `value` reference when that name resolves to a function.

Ids are `u32` indexes into those tables. The archive stores ranges into the Git blob. A signature shown in the UI is a slice of that blob. Listing the methods, fields, nested functions, and variables under a symbol scans that file's symbol table by parent id. The findings' 95th percentile file has a few hundred symbols. A sibling index can be added in the processor if a frame needs that list without a scan.

The queries the UI needs are lookups on those indexes:

- Opening a symbol address binary-searches the name-byte order and matches the chain. The byte can hit a short list.
- The innermost syntax span at a byte uses the span order. Take the rightmost symbol whose syntax span starts at or before that byte. When that span contains the byte, it is the innermost, because a nested span starts later, or starts at the same byte and is ordered after its parent. When the candidate ends before the byte, follow parent links until a syntax span contains it. The parent is the syntax node that contains the symbol. An enum variant is the parent of the fields in its body. A function prototype is the parent of its parameters.
- The binding in scope at a byte is the tightest symbol whose scope covers that byte. Sibling bindings overlap, so this query scans those candidates by scope length.
- A gutter click loads the line index. A character click turns the column into a byte with the newline table and uses the syntax query.
- A name lookup inside the file binary-searches the sorted name list. The repository-wide name map lives on the tree model.
- Callers of a function in the same file are that function's caller slice.
- The reference under a cursor binary-searches references by the start of their byte range.

The parent walk is bounded. The prototype already stops a structural walk at depth 64, and the processor keeps that bound.

The indexes are built once, in the processing job, so a query inside a file is a binary search. The tree model's name map is a hash map. The indexes repeat ids that a scan could recompute. The extra space stays linear in the number of symbols, references, and lines. We take that cost so the review interactions stay cheap. The source text and the syntax tree stay out of the archive.

Cross-file questions use a second model, keyed by the tree object id of the commit. It records each source path, the blob id at that path, the definitions required to build an address, a name map, and the call edges. Each call records whether the use is a direct call or a function passed by value. Facts that depend only on one blob stay in the file model. A cross-file target depends on the other files, so it lives on the tree model. The file cache is then still valid after some other file changes.

A file model is built the first time that path is opened. A tree model is built the first time a cross-file query runs, once the file models it needs are present, and it is stored when it covers that whole tree. The next query loads the stored tree model.

### Cache

The processing job can be expensive. Its input is a Git blob, which does not change, so the result can stay on disk for as long as we have room. We archive the file model and the tree model with [rkyv](https://rkyv.org/). A load uses [`rkyv::access`](https://docs.rs/rkyv/latest/rkyv/fn.access.html), which checks the bytes and returns a reference into the buffer. Queries run on that archived value. This crate forbids `unsafe`, so we use that checked API. rkyv's own unsafe code stays inside the rkyv crate, the same way Tree-sitter's C code stays inside its crate. A load does not rebuild the tables.

The directory is the platform cache directory from the [`directories`](https://docs.rs/directories) crate:

```rust
ProjectDirs::from("io.amendable", "Amendable", "reviewable")
```

`cache_dir()` on that value is:

- Linux: `$XDG_CACHE_HOME/reviewable`, or `~/.cache/reviewable` when the variable is unset, following the [XDG base directory spec](https://specifications.freedesktop.org/basedir-spec/latest/).
- macOS: `~/Library/Caches/io.amendable.Amendable.reviewable`.
- Windows: `%LOCALAPPDATA%\Amendable\reviewable\cache`.

The files under that directory are:

```text
code/<FORMAT_VERSION>/blobs/<grammar>/<aa>/<blob-id>.rkyv
code/<FORMAT_VERSION>/trees/<aa>/<tree-id>.rkyv
```

`<aa>` is the first two hex digits of the object id. The id is the full lowercase hex Git reports. The format version comes from `reviewable_model::cache::FORMAT_VERSION`. It changes when the model, the grammars, or the processor change. Maintenance leaves other format directories alone. We do not rewrite old archives. A miss under the current version runs the processor again.

The URL carries the commit id. The file cache key is the blob id plus the grammar. Opening `reviewable://commit/<oid>/<path>` reads that commit's tree, takes the blob id of the path, and loads the archive for that blob and grammar. Another commit that still has those bytes pays for the tree lookup and then uses the same archive. A rename of a file whose bytes did not change does the same.

The grammar is in the key because the blob does not record a language. Bytes under `src/main.rs` and the same bytes under a `.txt` path are different models. Two paths that share a grammar and a blob share one archive.

A worktree view uses that same blob archive. Its blob id is the hash Git would store for the current bytes: the repository's hash of `blob <size>\0` followed by the bytes. A clean file and the commit address of that same blob are one cache entry. An edit is a new blob id and a new archive. The previous archive stays until eviction.

A write goes to a temporary file in the same directory, then renames into place. When `access` rejects a file, we delete it and process again. The processor is deterministic for one blob, one grammar, and one format version. If two processes fill the same key, each may write, and the rename leaves one complete archive. Both results are the same bytes.

An archive remains valid until the format version changes or the cache has to shrink. A newer commit is not a reason to delete it. Past the cache's byte budget, tree indexes go first, because they are a join over file models that can be rebuilt from archives. After that, the least recently used blob archives go. Reading an archive updates its last-use time. Set `REVIEWABLE_CACHE_BYTES` to an unsigned decimal byte count to enable a soft limit for the current format. The default is unlimited. The indexing worker runs one maintenance pass per batch, protecting both displayed revisions’ blob IDs. Set `REVIEWABLE_CACHE_DIAGNOSTICS=1` to print cache counts, write volume and maintenance timing to stderr without source text or paths.

The prototype's size cap still applies until the processor exists. A blob over 256 KiB is not processed. The findings saw two Django tests over that cap. Its address opens the bytes, and it has no symbol model. Symlinks, gitlinks, and paths with no grammar are not processed.

## MCP and skills

None of this is in the prototype. The app should offer a feature-rich [MCP](https://modelcontextprotocol.io/) server so an agent from the connected upstream LLM provider can query almost anything it needs. The agent should not have to parse the code symbol by symbol or token by token. A tool that points at a place returns an address from Addresses and the code model. The agent opens that URL, and the app resolves it to the file, symbol, or range, including the line and byte range stored on that object.

The hover toolbar, the text-selection menu, and the line-selection menu should include skill buttons. The examples named so far are wait-what, which explains what is going on, and drawing a sequence diagram, plus other common LLM-backed skills for understanding how the code works.

Skills are customizable in settings. A user can define their own skill. The skill has a template that inserts the selected code, and the LLM answers the question or draws the diagram from that.

## Navigation

12 December 2026. The initial design for Vim-inspired keyboard navigation, levels and views, selection actions, and the floating navigation map is in [Keyboard navigation system](navigation.md). None of it is in the prototype yet.

### Source interactions

In a file view or diff view, the code viewport maps a pointer to a display
row and a Unicode scalar offset. Use the [source side](../GLOSSARY.md#sources-and-diffs)
to choose the path, source line and symbol index. A deleted line in Unified
belongs to Before, even in a single display pane. For a rename, use the
Before path for that line. A patch hunk header has no source line.

Pass the offset to `analysis::interaction::SourceLine::target`. The query
reads the symbol index and highlight spans without parsing or starting a
worker. It returns the name, its half-open Unicode scalar range, its UTF-8
byte column, its role and the available actions. Use the same result for
the symbol hover toolbar, modifier underline, click and context menu.
Text selection remains available even when there is no target.

| Evidence at the position | Expected behavior |
| --- | --- |
| Displayed text differs from the indexed line | Ignore the stale target |
| Parsed identifier | Use the resolver for definitions, references and calls, even inside a template |
| Highlighted string or comment | Suppress type requests and code actions. Documentation mentions may still identify a binding for highlighting |
| Code outside the symbol index, such as a primitive type | Allow a language service hover request without inventing a local definition |
| Neither parsed identifier nor available highlighting | Defer type lookup until evidence arrives |

Language rules belong in the grammar, symbol index or analysis layer. A new
language should not need a keyword list in the viewer. Language service selection and
UTF-16 request coordinates live in `analysis::hover`. The viewer owns the delay,
pointer geometry, click stability and presentation of replies.

When a type is unavailable, the selected language service can offer dependency
recovery. The symbol hover toolbar presents that offer and collects consent.
Analysis checks that the request still belongs to the same service and revision.
For Rust it reloads the Cargo workspace in the live process, retries the active
hover and refreshes Rust definitions in the existing symbol index. The syntax
index and results from other language services remain available.

For regression tests, vary the language, source side, index availability and spelling.
Use the same word in code and prose, and test the actions independently. See
`analysis::interaction::tests` and the PR diff view tests in `ui::text_view::patch`.

## Background jobs

Blocking work runs off the UI thread through the shared job runner in `src/ui/worker.rs`. `Worker` delivers one result. `StreamWorker` also delivers updates, such as progress text, before its result. Both wake the UI after each delivery and when the job panics, and the owner reads them without blocking in `eframe::App::logic`.

The owner keeps at most one job in a slot. Dropping or replacing the job sets its cancellation flag and discards anything it sent, so a superseded result cannot reach newer state. A generation counter is kept only when code outside the slot compares it.

A subsystem owns its slot together with the state the job updates. Callers ask for an operation and receive an outcome, and `ReviewApp` applies effects outside that subsystem, such as showing an error. The folder picker (`src/ui/app/picker/host.rs`) follows this pattern. Older jobs in `src/ui/app/jobs.rs` still pair a wait field with a generation counter.
