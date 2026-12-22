# Choosing how to review a repository

**Syntax parse only** works without Docker, Rust or Swift. Reviewable uses gitoxide for local history and diffs, and skips a read if gitoxide cannot complete it. Fetch and Pull are separate actions that can contact remotes and run system Git. Avoid those actions for untrusted checkouts. The worktree viewer and symbol index read regular files through directory handles and reject linked path components. Tree-sitter, Git decoding, caches and rendering still run on the host. Use a disposable, disconnected VM for known malware.

## Language server settings

Open **Settings → Language servers and containers** just below Theme. The defaults are **Podman / Docker** and **Ask every time**. A fresh snapshot waits for permission before starting tools. The banner shows the configured mode. Choose **Syntax parse only** or **Trust the project** immediately. If indexing is still running, trust queues analysis for that snapshot. Choose **Syntax parse only** in the status bar to cancel it. Reviewable remembers this restriction for the local repository. Use **Analysis…** in the status bar to choose again. Legacy directory grants never authorize execution.

- **Podman / Docker** sends indexed Rust or Swift text and definition queries to a local Linux container. The worker gets no checkout mount, host Cargo cache, daemon socket or external network. A missing runtime, unsupported resource policy, timeout or invalid reply leaves syntax navigation available. Reviewable never retries with host tools.
- **Host** runs Rust or Swift tooling against the live checkout with your account permissions. Project configuration can affect tool selection. Swift preparation can run plugins. Tools can read secrets, modify files or use the network. Switching to Syntax parse only clears semantic links and cancels analysis. It cannot undo earlier effects.
- **Always trust** starts analysis when an eligible index is ready. In mixed projects Rust takes priority over Swift. Changing mode resets the prompt to Ask every time. **Always trust on host** requires explicit acceptance in Settings. It can execute code from newly opened repositories and later updates without warning. Avoid it on computers used for untrusted reviews.

## Pull requests

Once you approve a PR for viewing or trust its author, the same analysis choices appear for the reviewed revision under **Ask every time**. Author approval alone never grants permission to run tools. A PR choice applies to its active review context, separately from the local checkout. Changing the reviewed commit replaces that context and cancels pending work. **Always trust** starts analysis automatically only for a known PR head or commit from a trusted PR author in this repository. **Review once** requires an explicit analysis choice.

Container mode uses the indexed Rust or Swift sources at the reviewed commit, even if you have a different branch checked out. Host mode requires the reviewed commit to match the checkout’s HEAD. If analysis fails, open **Logs** in the status bar to see the reason.

## First use

Install and start rootless Podman or Docker with Linux containers. Reviewable checks [fixed installation paths and local endpoints](../src/analysis/isolated/runtime.rs) on Linux, macOS and Windows. It prefers Podman reporting rootless mode, then Docker. Remote Docker contexts, PATH lookup and the old `REVIEWABLE_DOCKER` and `REVIEWABLE_RUST_IMAGE` overrides are unused. Desktop Podman requires a compatible local machine endpoint. The host CLI, engine, user config directory and their installation paths must be trustworthy.

For Docker Desktop, Reviewable checks the dedicated Linux engine pipe first. The shared `docker_engine` pipe can belong to Podman. Reviewable checks the server component names and OS before selecting Docker. To see which engine owns the shared pipe, run `docker --host npipe:////./pipe/docker_engine version` and check the Server section. If it lists Podman Engine, use native rootless Podman or start Docker Desktop in Linux container mode.

The first authorized run for each language builds a separate local image. The build needs registry and package network access and several GiB of disk space. The private build context includes the embedded [Rust recipe](../packaging/analysis/Dockerfile) or [Swift recipe](../packaging/analysis/Swift.Containerfile), worker source, manifest and lockfile. Rust builds also include the [download script](../packaging/analysis/vendor.sh) and the public package list described below. The reviewed checkout is never the build context. The Rust and Swift base images are pinned by release and digest. Cargo uses the checked-in lockfile. The final image starts from scratch and excludes the builder's shell and package manager. No prebuilt Reviewable image is downloaded or published. The launcher caches the full image ID under a hash of the inputs, engine, endpoint and selected machine identity, checks the ID on reuse and rebuilds after edits, upgrades that change inputs or image removal.

For a locked Rust workspace, a separate unprivileged build stage receives the names, versions and SHA-256 checksums of up to 2,048 crates.io packages. It downloads archives over HTTPS from `static.crates.io` without following redirects, verifies each checksum before unpacking and copies the packages into a read-only image layer. The registry sees the package names and versions. The build cache can retain this list and the downloaded libraries. A lockfile author controls the requested packages. Select **Syntax parse only** if those requests would disclose sensitive information. No project source, raw project manifests or host Cargo credentials go to this stage.

The cache key includes the sorted package list and checksums. Reviews with the same dependencies can reuse the image even if local files changed. A changed dependency set can cause a new download and image build. Git and private registry packages in the lockfile stop preparation. A trusted custom recipe must preserve the named stages, the worker's `--lsp` argument and the read-only `/opt/reviewable-vendor` directory.

**Edit Containerfile…** for Rust or **Edit Swift Containerfile…** for Swift places a separate copy (`Containerfile` or `Swift.Containerfile`) beside `settings.json` and opens it with the system editor. Existing edits are preserved. The log shows the file path. Remove the override to resume bundled recipe updates. Treat a custom recipe as executable code. Its build steps have network access and changes can weaken the worker checks. Keep the same entry point and protocol.

### Windows and WSL

Use a current supported WSL release (3.0.5.0 was tested) and the official Windows Podman MSI, preferably Podman **6.2.1 or newer**. [6.2.0](https://github.com/podman-container-tools/podman/releases/tag/v6.2.0) introduced native systemd support for new WSL machines. The [6.2.1](https://github.com/podman-container-tools/podman/releases/tag/v6.2.1) investigation verified the Rust worker and kernel limits on Windows 11 using a separate harness. Windows application discovery and Swift still need end-to-end verification.

Podman Desktop is the management UI. `podman --version` reports the Windows CLI. The engine runs inside a machine and can be older. Upgrading the CLI and restarting an existing machine preserves its previous systemd implementation. In testing, a 5.8.5 engine still had no delegated controllers after the CLI upgrade. Reviewable checks capabilities and accepts compatible engines regardless of the cgroup manager.

The name `reviewable-test` below is only an example. A compatible running default machine works directly. In PowerShell, check the current inventory and note the default connection.

```powershell
wsl --version
podman --version
podman machine list
podman system connection list
```

If you already have a suitable machine, start it if needed and skip initialization. Otherwise choose an unused name and create a **separate** machine. This keeps the old machine, containers, volumes and images in their original storage. Allow disk space for another machine and worker builds. Leave machines with active workloads running. If your provider requires stopping one, arrange downtime first.

```powershell
podman machine init --provider wsl --username user --rootful=false --update-connection=false --cpus 4 --memory 4096 reviewable-test
podman machine start reviewable-test
podman system connection list
podman --connection reviewable-test version
podman --connection reviewable-test info --format "{{.Host.Security.Rootless}} {{.Host.CgroupsVersion}} {{.Host.CgroupManager}} {{.Host.CgroupControllers}}"
```

Keep the existing default if prompted. On a first installation Podman may create an initial default. Look for `true v2` and at least `cpu`, `memory` and `pids`. The fresh machine reported `true v2 systemd [cpu io memory pids]`. No edits to WSL, systemd or cgroup files were needed. Choose **Podman / Docker** in Settings and retry via **Analysis…**. Logs identifies the selected machine.

Reviewable checks `C:\Program Files\RedHat\Podman\podman.exe` and then `Programs\Podman\podman.exe` under the Windows Local AppData known folder. It rejects reparse points, checks the executable’s Red Hat Podman Authenticode signature with system Windows PowerShell and holds the file open against writes and deletion. An unsigned binary, an unsupported signer or unavailable signature verification prevents selection. Reinstall from the official MSI if necessary. Keep the account, installation directory, helpers, SSH keys and Podman configuration trusted. A signature on the CLI cannot protect against other software controlling your account.

Reviewable tries the running `podman-machine-default` first, then other running machines in name order, skipping incompatible engines. It never starts, stops or reconfigures a machine or changes the permanent default. A rootful default is fine if a verified rootless connection exists. The managed connection must uniquely match the machine name, SSH user, port and identity, with a loopback address and nonzero UID user socket. Engine commands use that explicit URL and identity. For both seccomp staging and cleanup, Reviewable rechecks the inventory and passes the machine name and username to `podman machine ssh`. Staging verifies the login UID, writes only the bundled policy to a private temporary file and checks its SHA-256. If staging fails before creation, Reviewable can try Docker. Avoid switching or recreating machines during analysis. Podman resolves SSH machine names internally and inventory checks are not atomic with SSH.

## Troubleshooting

Open **Logs** from the status bar, or run **Show logs** in the command panel. The resizable bottom panel keeps up to 200 entries in memory. It reports runtime selection, builds, cache reuse, cancellations and failures. It translates recognized engine errors into hints without displaying raw worker stderr.

- If the app asks you to install or start a runtime, check the standard install location and start the engine or desktop VM. Retry through **Analysis…**.
- Before building an image, Reviewable checks the selected rootless Podman engine for cgroup v2 and the `memory`, `cpu` and `pids` controllers. If any are missing, Logs names them and Reviewable tries a separate local Docker Engine. If neither engine is usable, analysis stays in syntax mode.
- On Windows, `crun: open memory.max for writing: No such file or directory` can mean a legacy WSL machine lacks delegated controllers. Check the **engine** with the explicit connection above. A shell session may see different controllers. If the engine lists `[]`, follow the separate-machine steps above. See Podman issues [29966](https://github.com/podman-container-tools/podman/issues/29966), [29969](https://github.com/podman-container-tools/podman/issues/29969) and [29749](https://github.com/podman-container-tools/podman/issues/29749).
- If staging fails, check Windows OpenSSH and confirm `podman machine ssh --username user reviewable-test id -u` reports the UID in the connection socket path. If the worker started but the language server failed, check the language and snapshot requirements below. Choose **Syntax parse only** to continue without a secure runtime.
- The worker requires a positive `memory.max` no greater than 2147483648 and `memory.swap.max` equal to 0. On cgroup v2 swap is separate. Together these enforce at most 2 GiB and prohibit swapping source data through the worker’s swap allowance. Docker and Podman hosts without readable swap accounting fail closed even if swap is currently disabled. A missing, unlimited or nonzero swap ceiling stops the worker before it reads source input.
- Exit 125 from Podman usually indicates an engine error. A successful build and container creation do not guarantee the worker started. Reviewable inspects the container before cleanup and reports recognized errors. If Podman confirms that the worker never started and removal succeeds, Reviewable can try local Docker once with the same restrictions. A worker failure or unknown state leaves syntax navigation available. On Windows, check the Podman machine logs, access to the temporary seccomp profile and cgroup v2 delegation.
- For build errors, check free space, registry connectivity, certificate trust and any custom Containerfile. Builds time out after 20 minutes.
- If Docker cannot read or parse the profile, the failure is in the CLI before container creation. Docker reads the absolute path to `seccomp.json` in a private temporary directory and sends the profile to the engine. An engine that interprets inline JSON as a filename cannot use this interface. If the engine rejects custom profiles, keep Syntax parse only enabled and check the endpoint and Linux engine policy. An image cache hit only confirms that the image exists.
- Use a Linux engine with seccomp and enforced cgroup v2 limits. Rootless engines need delegated memory, PID and CPU controllers. Some engines silently ignore limits. The worker checks effective ceilings, no-new-privileges and seccomp **before reading input**. Unsupported systems stay in Syntax parse only.

## Scope and verification

The Rust worker receives indexed Rust files, Cargo manifests and the root `Cargo.lock` from the same revision over stdin. It omits host configuration, toolchain overrides and other files. Include a root manifest and commit an up-to-date lockfile for external dependencies. Without a lockfile only dependencies available inside the offline snapshot can resolve. For standalone Rust sources without Cargo inputs, the worker generates a minimal Rust 2024 package rooted at `src/lib.rs`, `src/main.rs`, `lib.rs` or `main.rs`.

Inside the container, Cargo validates the workspace offline with all features and uses `--locked` when a lockfile is present. The same rust-analyzer process handles the initial definition queries and later hovers. The client requests dependency source from the server for types in the vendored packages or Rust standard library. It never opens a container path on the host. Linux configuration, missing generated inputs, indexing limits, disabled build scripts and disabled procedural macros can affect results.

Compare **Logs** on the same revision in both modes. Rust reports query and resolved link counts and elapsed time. Container totals include discovery and any build. The separate analysis time starts after offline Cargo validation. A successful run with zero resolved links can still return useful hover types.

For Swift, the worker runs SourceKit-LSP on one synthetic Linux module. It omits package manifests and generates a compilation database from absolute source paths. No project build commands, plugins or dependencies are loaded. The generated database has a 16 MiB limit. Large projects, duplicate filenames across targets, Apple-only SDKs and imports from other packages can leave definitions unresolved. Use syntax navigation when semantic results are unavailable.

The launcher bounds the snapshot to 4,096 files and a 32 MiB encoded request. It caps each incoming Rust LSP frame and the complete Swift response at 4 MiB. Definition links must match known queries, target files and line ranges. A non-root worker runs with dropped capabilities, no new privileges, a read-only image, 256 MiB of writable scratch, 2 GiB of memory, two CPUs and 128 processes. Swift has a 120-second timeout. A Rust session stops when its last client is released and has a one-hour safety timeout. Retry analysis if that timeout expires. The disposable source copy lives in scratch. Cancellation requests forced removal by container ID. A process crash or daemon outage can leave containers behind. Check `docker ps -a` after an abnormal shutdown.

The [seccomp allowlist](../packaging/analysis/seccomp.json) starts with Linux x86-64 `strace -f -c` observations of the Rust cross-file fixture and includes process startup, timeout, file staging and libc compatibility calls. It denies unlisted calls including socket creation, ptrace, mount, unshare and BPF. It masks namespace flags on clone and returns ENOSYS for clone3 to allow libc fallback. This is a compatibility profile, not a proven minimum. Retest after toolchain or architecture changes. Reviewable never retries with seccomp disabled.

From a trusted Reviewable tree, run the end-to-end check on a capable engine.

```sh
cargo test --locked --lib container_workspace_resolves_dependency_types_after_indexing -- --ignored --nocapture
cargo test --locked --lib resolves_cross_file_reference_in_docker -- --ignored --nocapture
cargo test --locked --lib resolves_swift_reference_in_container -- --ignored --nocapture
```

The workspace test checks a cross-crate definition and two hovers for a type from a locked registry dependency. The other tests check standalone Rust and Swift definitions. All three use normal engine discovery and fail on setup errors. Check the selected engine in the output. Repeat to check image reuse and again after an authorized idle-machine restart. The [design review](trust-and-sandboxing.md) describes residual risks and longer-term work, including stronger VM boundaries and isolating host parsers.
