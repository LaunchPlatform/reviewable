# Reviewable

Reviewable is an open-source desktop app for reviewing Git commits and GitHub pull requests.
Read a change in the context of the whole file, trace a function back to its callers,
and leave your working tree untouched.

[Download Reviewable](https://github.com/LaunchPlatform/reviewable/releases/latest) · [Build from source](docs/development.md) · [User guide](docs/review.md)

![Reviewable code review demo](docs/reviewable-demo.gif)

## Try your first review

1. **Open a repository.** Choose **Project → Open project** and select a local checkout.
   For unfamiliar code, choose **Syntax only** to inspect it without running project tools.
2. **Pick a change.** Select **Git** for local review without signing in.
   Choose a commit, then a changed file. To compare two commits, Shift-click the second one.
3. **Follow a call.** Hover over a function name on the After side and choose **Call path to here**.
   If the map shows callers, click a highlighted line of code to open the call site.
   Use **Back** to return to the diff.

Prefer the keyboard? Press **Alt+Z** for [Zen mode](docs/review.md#zen-mode).
Use **J** and **K** to move between changes and **Tab** to switch diff layouts.

## Review with GitHub or AI

- [Connect GitHub](docs/github.md) to open a pull request in **PRs**.
  [Add comments to a pending review](docs/review.md#comment-and-submit-a-review) and submit them together.
- [Set up Ask AI](docs/ai-guide.md) to ask about selected lines or a whole diff.
  Your model can receive code and earlier chat turns. Symbol inspection and call paths work locally without AI.

## Installation and help

The [latest release](https://github.com/LaunchPlatform/reviewable/releases/latest) includes installers for
macOS (Apple Silicon), Windows (x64) and Linux (x64 and ARM64, `.deb` or `.rpm`).
The macOS app is ad-hoc signed and the Windows installer is unsigned, so you may see a security prompt.

Reading the copy included with the Windows installer? [Open this README on GitHub](https://github.com/LaunchPlatform/reviewable#readme) to follow the guide links.

- [Open a repository from the terminal with `revw`](docs/cli.md)
- [Set up language servers and Rust type hover](docs/language-setup.md)
- [Troubleshoot a problem](docs/diagnostics.md)
- [Run checks and explore Storybook](docs/development.md#checks) · [Project glossary](GLOSSARY.md)

## Sponsor

[Launch Platform LLC](https://launchplatform.com) builds Reviewable for
[Amendable](https://amendable.io), a Git hosting service for on-demand repositories.

<p align="center">
  <a href="https://amendable.io"><img src="assets/amendable.png" alt="Amendable" width="280" /></a>
</p>

## License

MIT. See [LICENSE](LICENSE). Third-party icon notices are in [assets/icons/seti/NOTICE](assets/icons/seti/NOTICE).
