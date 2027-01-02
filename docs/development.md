# Building Reviewable

[Windows](#windows) · [Linux, macOS or WSL](#linux-macos-or-wsl-with-devenv) · [Checks](#checks) · [Storybook](#storybook) · [Releases](#releases-and-installers)

## Windows

Install these three tools, then open a new terminal so `git` and `cargo` are on `PATH`.

1. [Git for Windows](https://git-scm.com/download/win). In the installer, choose "Git from the command line and also from 3rd-party software". Git for Windows is only the fallback. The app reads the repository with [gitoxide](https://github.com/GitoxideLabs/gitoxide) first. If one call cannot be finished that way, that call uses the `git` binary.
2. [rustup](https://rustup.rs/). The Visual Studio toolchain is the one you want on Windows. This repo pins Rust 1.99.1 in `rust-toolchain.toml`. The first `cargo` command in the repo asks rustup to install that toolchain (stable is fine as the default; the pin overrides it here).
3. [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the **Desktop development with C++** workload. Tree-sitter compiles its grammars as C, and that workload provides the compiler. You do not need GTK, OpenSSL, pkg-config, or libgit2.

Run these commands in the new terminal.

```bat
git clone https://github.com/LaunchPlatform/reviewable.git
cd reviewable
cargo fast C:\path\to\your\repo
```

For an optimized build, use `cargo run --release --bin reviewable -- C:\path\to\your\repo`.

### Faster iteration after a pull

Run `cargo fast` from the Reviewable checkout so Cargo can find the alias in
`.cargo/config.toml`. To open the checkout itself, run

```bat
cargo fast .
```

The first run builds dependencies in a separate directory (`target/fast` by
default). Keep it between pulls so Cargo can reuse the work. This profile keeps
incremental compilation and debug assertions, but skips debug symbols to reduce
compile and link time on Windows. Use `cargo run --bin reviewable -- .` when you need
debugger support or detailed backtraces.

On x64 Windows MSVC, the alias uses Rust's bundled LLD linker. Switching
linkers can rebuild dependencies once. Close the previous fast build before
rebuilding on Windows so Cargo can replace the executable.

The alias reports `local` in diagnostics so a Git revision change alone
doesn't rebuild the app. For a revision-stamped build with the default
linker, use `cargo run --profile fast --bin reviewable -- .` instead.
Cargo's `Finished` line shows how long the build took.
The time from `Running` until the window appears is launch time.

### Preview a trusted GitHub branch or pull request on Windows

From the root of a Reviewable checkout, use 64-bit Python 3.11+ with Tk
and `psutil` available in isolated mode. Install once per checkout and
repeat the install after updating the launcher.

```powershell
python -I scripts/preview.py --install
.\preview 123
.\preview new-awesome-feature
.\preview
```

The same install adds `preview-storybook.cmd`. Run the installer again if
you already have only `preview.cmd`. Use a PR number or branch to open
the Storybook catalog, list examples, or review a selection in order.

```powershell
.\preview-storybook 123
.\preview-storybook new-awesome-feature --list
.\preview-storybook 123 --review --component "PR stack" --story "Open dependencies" --component "Pull requests" --story "Overview and changed files"
```

Use **Next** and **Previous** to step through the review. You can reuse
everything after the standalone `--` in a Storybook Cargo command.

Open as many Storybook windows as you need, including while the app preview
is running. Each uses a separate detached worktree and Cargo output directory.
Your checkout, uncommitted files and app preview stay in place. A new concurrent
window needs a first build. Closing it removes its clean worktree and keeps the
build cache under the Git directory for reuse. Storybook refreshes its last
target when you omit the PR or branch and the source checkout is unchanged.
Otherwise it follows the current branch or detached app preview.

For faster repeat builds, install [sccache](https://github.com/mozilla/sccache)
0.23 or newer on `PATH` and rerun `python -I scripts/preview.py --install`.
The launcher shares compiled libraries across fresh worktrees, including
incremental builds. Cargo still links the executable. Revisions that embed
checkout paths may need to recompile. Without a compatible sccache, the
launcher uses Cargo as usual. Setting `RUSTC_WRAPPER` or
`CARGO_BUILD_RUSTC_WRAPPER` in the environment disables auto-detection.

To [capture diagnostics](diagnostics.md#capture-one-run-for-sharing)
for one preview, use a new file outside the checkout. Reinstall the launcher
after updating `scripts/preview.py` so the local copy accepts `--log-file`.

```powershell
$log = Join-Path $HOME "reviewable-$(Get-Date -Format yyyyMMdd-HHmmss).jsonl"
.\preview 123 --log-file "$log"
```

The app writes the file locally. Close the preview and review it before sharing.
Omit `--log-file` on the next run to stop capturing.

Only preview code you trust. Cargo can execute code from the target during
the build. Close the previous **app** preview before running `.\preview` again.
The app command fetches the PR head
or remote branch from `github.com` (or `origin` if absent), stashes staged,
unstaged and untracked changes, then checks out the commit detached and
runs the fast build. Ignored caches and local branch tips stay in place.
Without arguments it follows the current branch's configured upstream,
falls back to the same branch name, or refreshes the last detached preview.
To recover edits, switch back to the original branch and use
the printed `git stash apply --index` command.

In `LaunchPlatform/reviewable`, the app preview opens the matching PR when the
open PR list loads. A branch preview matches the exact head branch in that
repository. If there is no unique match, the current view stays open.

The version button at the bottom right shows “Preview” on preview builds.
Hover over it to see the target and short commit ID. PR previews include the
branch name when an authenticated GitHub CLI confirms it for the fetched
commit. Older builds get a click-through Windows overlay. The installer
keeps both launchers and `.reviewable-preview.py` local via Git's info/exclude
so they survive switching branches. Run `python -I scripts/test_preview.py`
to test switching against a disposable local remote.

## Linux, macOS, or WSL with devenv

[devenv](https://devenv.sh/getting-started/) provides Rust, rustfmt, clippy, a C compiler (`cc`), pkg-config, and git. `rust-toolchain.toml` still selects 1.99.1 when the shell's cargo is rustup.

```bash
devenv shell
run /path/to/repo
```

`run` builds Reviewable and opens it. Use `storybook` to open the component catalog or `storybook --list` to list stories. To launch Reviewable without staying in the shell, use `devenv shell -- run /path/to/repo`.

The shell includes sccache and Python with psutil. Run
`python3 -I scripts/preview.py --storybook 123 --list` to preview a PR.
Only the preview launcher enables sccache. Ordinary Cargo builds and the
local `storybook` command keep their existing settings.

On Linux, devenv configures a native Cargo runner that supplies Wayland, X11, keyboard and graphics libraries when a binary starts. After updating, open a fresh `devenv shell` or run `direnv reload`. With `cargo run --features storybook --bin storybook`, look for `reviewable-gui-runner` in Cargo’s `Running` line.

With [direnv](https://direnv.net/), `direnv allow` once, then `run /path/to/repo` from the repo directory.

Without devenv, a system install of Rust 1.99.1, a C compiler, and git is enough:

```bash
cargo run -- /path/to/repo
```

## Troubleshooting

[Capture detailed diagnostics for one run](diagnostics.md#capture-one-run-for-sharing)
with a new file in your home folder.

```sh
cargo run --bin reviewable -- --log-file "$HOME/reviewable.jsonl" .
```

Reproduce the problem, close Reviewable and inspect the file before sharing.
The same command covers app navigation, background jobs, Git, GitHub and Codex.

## Checks

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
cargo test --workspace --locked
```

`--all-features` turns on `storybook`, which builds the component stories and the test that paints every story. The second `cargo test` checks the default build without them.

## Storybook

Storybook runs offline with fixture data. Browse **Components** for individual widgets, **Integrations** for pages and workflows, and **Foundations** for shared colors.

```bash
cargo run --features storybook --bin storybook
cargo run --features storybook --bin storybook -- --list
cargo run --features storybook --bin storybook -- --component "Code annotations"
cargo run --features storybook --bin storybook -- --component "PR stack"
cargo run --features storybook --bin storybook -- --story "Two commits compared"
cargo run --features storybook --bin storybook -- --component "Pull requests" --story "Overview and changed files"
```

To review a set of changes, start Storybook with `--review`. Repeat `--component` in the order you want to visit the examples. Add `--story` after a component to choose a specific example. Repeat the same component to compare several states.

```sh
cargo run --features storybook --bin storybook -- --review \
  --component "PR stack" --story "Open dependencies" \
  --component "Pull requests" --story "Overview and changed files"
```

The review list appears above the full catalog. Click **Next** or **Previous** to step through the list, or click a row to jump to it. **Hide list** gives the catalog more room. Search, filter and open any story without losing your place. Click **Resume** to return to the current review item with your catalog filters intact.

Ctrl-click a folder (Cmd-click on macOS) to expand all its subfolders. Search by folder, component, story name or tag. Type `#` to complete a tag from the story badges with the arrow keys and Enter or Tab. Click a **#stack** badge in the catalog or preview to compare stack examples across folders. Click the **×** on a tag pill to remove that filter, or use the **×** beside the field to clear the whole search. Open **PR stack** for the diagram alone or **PR stack pages** for full-page examples. The command line accepts a group name or full path such as `Components/GitHub/PR stack`, ignoring capitalization. A component alone opens its first story. If several components share a story name, specify both flags. **Fit** follows the window width and **Fixed** lets you test a narrow sidebar.

Open **Mermaid sequences** to try the [sequence diagram examples](mermaid-sequences.md) used in pull requests. Scroll sideways to inspect a wide diagram, or use the code and copy buttons to check its source.

In **Annotation diagrams**, open **Cache walkthrough** to read an explanation with a flowchart and sequence diagram. Each diagram has its own Mermaid source and copy buttons. In **Diff annotations**, compare **Annotated added line**, **Annotated deleted line** and **Both sides annotated**. Unified shows the After file and keeps both sides’ annotations. Select **Added line 43** on an annotation or review to highlight the After line in the current view. Select **Deleted line 43** to open Split and highlight the Before line. Switching views preserves drafts, replies and model choices. Collapse an annotation with the caret to keep the conversation and draft. Annotations open in reading mode. Click **Reply**, or click the explanation and press Tab to type. Try **Focused annotation** under **Code annotations** to start with the block highlighted. Escape closes the editor and keeps the draft. **Resume draft** opens it again. The model picker sits inside the follow-up field.

**Upstream comments** shows sample GitHub and GitLab threads. In **Pending GitHub review**, click a code line or reply to an existing GitHub thread, then choose **Add to review**. Open **Pending** to inspect, discard or submit pending comments together. Submissions stay local and reset when switching stories. Linked handles open external profile pages.

The stories live in `src/ui/stories/`. [docs/ui-components.md](ui-components.md) explains how to add one.

## Releases and installers

GitHub Actions builds installers for macOS (Apple Silicon `.dmg`), Windows (x64 `.exe`), and Linux (x64 and ARM64 `.deb` and `.rpm`):

- **Pull request build**: Comment `/build-app` at the start of a comment on an open pull request (requires write access to the repository). On fork pull requests, pin the reviewed commit SHA with `/build-app <sha-prefix>` (at least 7 hex characters). The workflow builds installers for that exact commit and replies to the PR with direct artifact download links.
- **Branch build**: Run the **Build Installers** workflow from the Actions tab on any branch (or run `gh workflow run build-installers.yml --ref <branch>`).
- **Tagged release**: From `devenv shell` (or `./scripts/release.sh`), run `release 0.1.0` (add `--bump` to update `Cargo.toml` / `Cargo.lock` first, or `--dry-run` to preview). It checks git state, creates a GPG-signed annotated tag signed by the pinned release key (`A57616E62A499B512EDA662E0FC8D7008588874B`, `.github/keys/release-signing-key.asc`), verifies the signature locally with the same check as CI, pushes the tag, and optionally watches the GitHub Actions run. Once the release assets are uploaded, `sign-release 0.1.0` can detach-sign `SHA256SUMS.txt` and upload `SHA256SUMS.txt.asc`. The Release workflow can also be re-run manually for an existing signed tag via `workflow_dispatch`.

macOS `.dmg` bundles are ad-hoc signed and Windows `.exe` installers are unsigned, so macOS Gatekeeper or Windows SmartScreen may prompt before first launch.
