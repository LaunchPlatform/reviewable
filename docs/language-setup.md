# Setting up code intelligence

## Optional language servers

Trusting a checkout allows installed language servers to run project tools and read
project configuration. Use **Syntax only** for unfamiliar code. Install servers on
the host and restart Reviewable after changing PATH. Reviewable does not install
servers or dependencies. Each language can fall back to syntax independently.

| Sources | Server on PATH | Setup |
| --- | --- | --- |
| Swift | sourcekit-lsp | Swift 6.1 or later, writable module cache and a supported build description |
| Python | pyright-langserver | Pyright and Node |
| Go | gopls | Local Go toolchain and module cache |
| Java | jdtls | Eclipse JDT LS launcher and compatible JDK, tested with JDK 21 |
| TypeScript and JavaScript | typescript-language-server | Node and TypeScript with tsserver.js. Optionally set REVIEWABLE_TSSERVER to its absolute path. |
| C and C++ | clangd | Compilation database recommended for project flags and includes |
| C# | csharp-ls | Compatible .NET SDK and MSBuild project |
| Kotlin | kotlin-language-server | JDK and locally available project dependencies |
| Ruby | ruby-lsp | Ruby with the server gem and project bundle prepared |

These servers use the trusted local checkout, including for eligible PRs whose
language inputs match it. They can refine definitions, references and caller
paths. Hover shows a compact signature. A linked type requires server support
and an unambiguous local declaration in the signature. See the
[language audit](language-services.md) and [additional languages](extended-grammars.md) for coverage and limitations.

## Rust type hover

Trust a project only if you are comfortable running its language server. Reviewable
uses rust-analyzer offline with build scripts and procedural macros disabled. In a
trusted checkout that uses rustup and has a lockfile, prepare the toolchain and
Cargo cache before opening the review.

```sh
rustup component add rust-analyzer rust-src
cargo fetch --locked
```

For local reviews run those commands in the project. PR snapshots omit repository
toolchain overrides. Check `rustup show active-toolchain` outside the checkout and
install the components for that toolchain too if it differs. Fetch dependencies
from a trusted checkout matching the After revision.

Rust type hover requires **project trust**. For a **PR snapshot**, it also
requires **PR author trust**. **Review once** and the **Before** side of a
diff use syntax only.

When Cargo reports missing dependencies, the **symbol hover toolbar** offers
**Download dependencies** and **Copy command** if the project root contains
both `Cargo.toml` and `Cargo.lock`. Choose **Allow once** to run
`cargo fetch --locked` for the active revision. Cargo may contact registries
and Git hosts. The Rust language service stays offline.

To fetch manually, run the copied command in a trusted checkout matching the
active file or the **After** revision of the diff. Then choose **Retry**.
Reviewable reloads the Cargo workspace in the existing rust-analyzer process,
retries the active hover and refreshes the Rust results in the symbol index.
You can cancel from the progress indicator. If navigation refresh stops after
the type appears, choose **Retry navigation** to refresh definitions offline.

For other unavailable types, **Retry** repeats the hover query. If standard
types such as `Option` are missing, check `rust-src` and reopen the project
or PR after installing it.

## Indexing performance

Reviewable sizes indexing and rust-analyzer workers from available CPUs. See [worker settings and checkout benchmarks](performance.md#opening-a-checkout-and-indexing-symbols) to tune concurrency, limit Rust queries or measure opening time, CPU use and peak memory.
