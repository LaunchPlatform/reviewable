# Reviewing untrusted code in Reviewable

Decision proposal based on source at `6540aaf` and upstream documentation. This document records the original design review. See [current behavior and container setup](isolated-analysis.md) for the implemented subset.

**Treat “Trust project” as permission to run project-influenced tools with your account's privileges.** For an unfamiliar repository, choose **View only**. For known malware today, use a disposable VM for the entire viewer, with networking, shared folders, clipboard, agents and credentials disabled. Import only the sample and discard the VM afterward.

**Recommendation** — Make local viewing useful without a toolchain. Offer isolated analysis as a separate, optional feature. Start with a pinned Linux container image for Rust on all three desktop platforms. For deliberately hostile samples require a disposable VM boundary, including on Linux. Keep native host analysis an explicit exception. No mode can promise zero risk.

## What the switch did at the reviewed revision

| Decision | Behavior | Security consequence |
| --- | --- | --- |
| Ask or Syntax only | Tree-sitter, textual symbols and Rust module navigation remain available. Neither language server runs. | Reduces exposure to build tools. Reading files, Git data, caches and native parsing still use host resources. |
| Trusted | Once the index is ready, eligible Rust and Swift providers can both run. The servers are separate processes rooted in the checkout. | Process separation helps with crashes. The launches do not establish a filesystem, credential, network or resource sandbox. |
| Use syntax only | Requests cancellation, restores the syntax index and queues persistence. Cancelling just the analysis job leaves trust intact. | Revocation affects future work. It cannot undo earlier effects or guarantee every descendant has exited. |

The [trust store](../src/analysis.rs) saves the choice in application data keyed by the canonical root path when available, with a path fallback. Missing or mismatched records return to Ask. **The grant follows the directory.** A new branch, different pull request or replacement checkout at that path can present different inputs. [Provider validation](../src/analysis/providers.rs) compares known sources and build inputs for revision reviews, but servers read the live checkout. External dependencies, generated inputs and some untracked files are outside that comparison. Matching inputs improve navigation accuracy without proving safety.

See [job dispatch and cancellation](../src/ui/app/jobs.rs), [banner wording](../src/ui/trust.rs) and [revision indexing](revision-indexing.md).

### Risks in order of product priority

1. **Host execution during analysis — high impact.** [Rust startup](../src/analysis.rs) includes tool discovery and version checks. Reviewable requests disabled build scripts, procedural macros, diagnostics and checks on save, and requests offline Cargo operation. Keep those settings. The [rust-analyzer security guide](https://github.com/rust-lang/rust-analyzer/blob/master/docs/book/src/security.md) explicitly assumes trusted code and documents project control over compiler selection. Offline Cargo settings do not impose network restrictions on all subprocesses. Depending on host permissions, effects could include reading private files, transmitting data or modifying other projects.
2. **Swift preparation — high impact under the same grant.** Swift sources with a qualifying build description (`Package.swift`, `buildServer.json` or `compile_commands.json`) can enable [SourceKit-LSP](../src/sourcekit.rs). Reviewable requests background indexing and preparation, a scratch directory and forced resolved versions. [Background indexing](https://github.com/swiftlang/sourcekit-lsp/blob/main/Documentation/Enable%20Experimental%20Background%20Indexing.md) can build modules. Package preparation can involve plugins. A lockfile constrains dependency selection, not what selected code does. Actual behavior depends on the toolchain and project. The package warning in the banner is narrower than the scope of the grant.
3. **Automatic reuse — high impact when inputs change.** A prior decision may enable analysis without a fresh prompt. Someone reviewing an unfamiliar change in their own project may reasonably trust the maintainer while distrusting the change.
4. **Opening and browsing — residual exposure for everyone.** The [Git CLI fallback](../src/git/cli.rs) can invoke system Git independently of language-server trust. Git behavior depends on operation and configuration. Native grammars, object decoding, large diffs and indexing also process untrusted bytes. Plan for crashes, memory pressure, misleading display and unintended file access. These are reasons to limit authority and work, not findings of successful compromise.

The original README promised fresh-clone viewing without running project code. Keep that as an acceptance criterion. Distinguish a fresh clone from an arbitrary existing directory with local configuration, and viewing from fetching, checking out or building.

## Proposed user choices

- **View only** by default, including first open, restored tabs and revision changes. No project-directed commands, language tools, dependency installation, automatic network requests or external content loading. Keep basic text and diff viewing available when richer functions are unavailable.
- **Analyze in isolation** for a named provider and immutable snapshot. Show the runtime, effective boundary, target and missing dependencies. If unavailable or policy enforcement fails, stay in View only and explain the limitation. Never retry on the host automatically.
- **Run on this computer** as a separate, per-session advanced action for a named provider. Suggested prompt — “Rust analysis can run tools selected by this checkout. They may read your files, change them and use the network. Allow once?” Give Swift its own preparation and plugin warning. Invalidate on input changes and recheck before launch. Live host tools can still observe changes mid-run. Do not offer this mode for hostile samples.

Migrate remembered Trusted entries to Ask with viewing active. Preserve Syntax choices. Remember a preference for isolated analysis only if the required policy can still be enforced. Show the active mode in the existing status area. Separate stopping a job from revoking permission.

## Which boundary fits?

| Option | Fit | Important limits |
| --- | --- | --- |
| Linux OCI image under Docker or Podman | Practical first backend for existing Linux binaries. Linux can run rootless. Windows and macOS generally use a Linux VM. | The image packages software. Runtime policy supplies isolation. Linux containers share a kernel with their Linux host. Desktop VMs may share other workloads and host integrations. Runtime setup, disk usage and cold starts are real costs. |
| Disposable VM per review | Preferred for intentionally hostile projects. Provision a clean guest, copy inputs, return bounded results, destroy it. | Higher startup and memory costs. Hypervisors and packaging differ by OS. A general-purpose developer VM with shared home directories defeats the goal. |
| Native OS helpers | Useful for low-overhead parsing or platform-specific SDKs. Linux can use bubblewrap with namespaces, seccomp and cgroups. Windows can use AppContainer with narrow ACLs plus a Job Object. On macOS prototype a separately signed App Sandbox XPC service with minimal entitlements. | Three policies and test matrices. A Job Object alone only manages processes and limits. Verify child tools, signing, SDK access and writable areas before claiming equivalent protection. |
| Wasmtime with constrained WASI imports | Good candidate for portable parsers and small purpose-built analyzers. Provide bytes and bounded output, no ambient filesystem or network, limit memory and execution fuel. | Requires compatible modules and carefully limited host calls. Cannot directly run stock native rust-analyzer, Cargo, SwiftPM or SourceKit-LSP binaries. |

Use a **common Rust interface with different backends**. A Linux image provides Linux semantics even on Windows and macOS. Target-specific Rust configuration, native dependencies, Windows SDKs and Apple frameworks may yield incomplete results. Start with Linux Rust, then test Linux-compatible Swift packages. Leave Apple SDK projects on syntax until a macOS backend is validated. Apple’s [container](https://github.com/apple/container) also runs Linux guests.

Design references include [Docker’s security model](https://github.com/docker/docs/blob/main/content/manuals/engine/security/_index.md), [bubblewrap’s policy responsibilities](https://github.com/containers/bubblewrap), [AppContainer isolation](https://github.com/MicrosoftDocs/win32/blob/docs/desktop-src/SecAuthZ/appcontainer-isolation.md), [Job Objects](https://github.com/MicrosoftDocs/win32/blob/docs/desktop-src/ProcThread/job-objects.md), [Apple App Sandbox](https://developer.apple.com/documentation/security/app-sandbox) and [Wasmtime security](https://github.com/bytecodealliance/wasmtime/blob/main/docs/security.md). Validate macOS entitlements and compatibility in a prototype.

## Implementation plan

### 1. Bound the viewer first

- Give viewing a local, read-only Git path. Use gitoxide with restricted configuration and external helpers disabled. If an operation cannot meet that policy, omit it or run it inside isolation. Keep authenticated fetch and GitHub actions outside viewing and explicitly initiated.
- Read revision blobs directly. For worktrees, use directory-relative, no-follow file operations with containment enforced at open time. Skip links, junctions, special files and ambiguous paths. Reject traversal, case collisions and unsupported names when copying across filesystems. Treat symlinks as displayable link text where available.
- Cap file count, expanded bytes, line length, diff work, parse time, cache decoding and output. Fall back to truncated plain text. Expose bidi and control characters visibly. Move native parsing and complex Git decoding into restricted workers for hostile inputs. A background thread improves responsiveness but shares the application's privileges.

### 2. Put the whole analysis job behind one boundary

Use [provider dispatch](../src/analysis/providers.rs) as the integration point. Define a Rust `AnalysisRunner` taking a provider enum, snapshot ID, policy, limits and cancellation token. Return typed progress and semantic links. Keep the UI and trust database outside. Run discovery, version probes, preparation, the LSP client, server and descendants **inside** the worker. Reuse existing provider logic there. No repository-supplied launch arguments or runtime selection.

For the first prototype use `std::process::Command` with an approved absolute runtime path, fixed argument vectors, a clean environment and a private working directory. Use a local runtime only. Keep daemon access exclusively in the trusted launcher. Docker daemon control can confer extensive host authority. Prefer rootless deployments. Verify effective restrictions on each supported runtime and version.

| Channel | Required policy |
| --- | --- |
| Inputs | Copy a bounded allowlist of regular files into a fresh private snapshot. Exclude Git metadata, secrets, host build outputs and unrelated files. Never mount the live checkout or home. Use snapshot-relative paths throughout. |
| Toolchain | Use a verified, digest-pinned multi-architecture image with fixed tools and preloaded dependencies. No project Dockerfile, automatic pulls or builds on the host. Missing dependencies produce partial navigation. Provision updates separately. |
| Permissions | Non-root worker, read-only image and source, private size-limited scratch for home, temporary files and builds. Drop capabilities, prevent privilege gain, enforce syscall filtering. No host namespaces, devices, agent sockets, daemon socket, inherited credentials or host IPC. Disable external networking including host access. |
| Results | Use bounded framed messages over pipes. Validate schema, lengths, file IDs, ranges and snapshot generation. Resolve only against the input manifest. Reject arbitrary paths, URLs, edits and commands. Bound logs and keep results separate from trusted caches. |
| Lifetime | Enforce memory, CPU, process, disk, output and wall-time budgets. On cancellation, timeout or revocation terminate the entire sandbox by runtime ID, verify exit and remove scratch. Reap abandoned jobs after crashes. Killing the launcher alone is insufficient. |

Perform staging and cleanup on background workers. Preserve the existing generation checks and cancellation UI. Never publish stale links. Isolation protects the machine within its stated limits. A compromised analyzer can still lie about definitions or callers, so retain direct access to the original text.

### 3. Release gates

Run the same benign fixture suite on Linux, Windows and macOS for each supported backend. Use synthetic data and instrumented stub tools.

- First open, restored sessions and migrated trust records launch no language tools. Viewing works offline without a container runtime. Unsupported Git operations degrade visibly.
- Only the selected provider starts. A changed snapshot discards old results. A small offline Rust project resolves a known cross-file definition. Missing SDKs or dependencies retain syntax navigation.
- A test worker can read its snapshot and write scratch. It cannot read a synthetic host-only marker, alter the original, see a dummy environment secret, reach a controlled network listener or access host agent sockets.
- Oversized inputs, malformed worker replies, out-of-snapshot links and exhausted budgets terminate or degrade cleanly. Cancellation leaves no descendant or reusable writable state. Runtime failure never starts host analysis.
- Measure cold and warm startup, peak memory, image size and navigation coverage before enabling automatic isolated analysis. Record supported platform/runtime combinations and residual risks with each release.
