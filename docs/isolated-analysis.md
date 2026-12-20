# Choosing how to review a repository

**View only** works without Docker, Rust or Swift. Reviewable uses gitoxide for local history and diffs, and skips a read if gitoxide cannot complete it. Fetch and Pull are separate actions that can contact remotes and run system Git. Avoid those actions for untrusted checkouts. The worktree viewer and symbol index read regular files through directory handles and reject linked path components. Tree-sitter, Git decoding, caches and rendering still run on the host. Use a disposable, disconnected VM for known malware.

After indexing, choose a provider from the banner or **Analysis…** in the status bar. Each choice applies to the current index. Switching revisions or reopening never restarts tools automatically. Reviewable remembers View only. Earlier “Trust project” grants are ignored.

- **Rust in Docker** sends indexed Rust text and definition queries to a local Linux container. The container gets no checkout mount, dependency cache, daemon socket or external network. A missing runtime, unsupported resource policy, timeout or invalid reply leaves syntax navigation available. Reviewable never retries with host tools.
- **Run Rust on host** and **Run Swift on host** start the selected provider with your account privileges against the live checkout. Use these only for code you trust. Project configuration can influence compiler selection and Swift preparation can run plugins. Selecting View only clears semantic links and cancels analysis. It cannot undo earlier effects.

## Provision the experimental worker

Build from a **trusted copy of Reviewable**, outside the project you intend to inspect. The Dockerfile builds a Linux worker with the pinned Rust release, rust-analyzer and Rust sources. Building the image downloads dependencies and runs build steps. Provision it separately from viewing.

Use Docker Engine or Docker Desktop with Linux containers, the default seccomp profile and enforced cgroup v2 limits. Rootless Docker needs delegated memory, PID and CPU controllers. The worker checks effective ceilings before reading input. Some daemons silently ignore requested limits. Those machines will remain in View only.

On Linux or macOS, from the trusted Reviewable tree, run the following in the same terminal used to launch the app.

```sh
docker build -f packaging/analysis/Dockerfile -t reviewable-analysis .
export REVIEWABLE_DOCKER="$(command -v docker)"
export REVIEWABLE_RUST_IMAGE="$(docker image inspect reviewable-analysis --format '{{.Id}}')"
cargo run -- /path/to/review
```

The default socket is `/var/run/docker.sock`. For rootless Docker or Docker Desktop on macOS, set `REVIEWABLE_DOCKER_SOCKET` to the absolute local socket path if needed. Remote contexts are intentionally unsupported.

For Windows PowerShell with Docker Desktop in Linux mode, use the local Docker Engine named pipe.

```powershell
docker build -f packaging/analysis/Dockerfile -t reviewable-analysis .
$env:REVIEWABLE_DOCKER = (Get-Command docker.exe).Source
$env:REVIEWABLE_RUST_IMAGE = docker image inspect reviewable-analysis --format '{{.Id}}'
cargo run -- C:\path\to\review
```

The CLI must be an absolute executable path. The worker must be selected by a full local `sha256:` image ID. A tag alone is rejected. Rebuild and update the ID when upgrading Reviewable. Treat the CLI, daemon, endpoint and image as trusted software. Never source these variables from the repository being reviewed.

## Scope and verification

The worker creates a synthetic Rust 2024 package with a library or binary rooted at `src/lib.rs`, `src/main.rs`, `lib.rs` or `main.rs`. Only indexed Rust sources are copied, including any sensitive text in them. There is no real Cargo manifest, workspace, external dependency graph, build script execution or procedural macro expansion. Links may be incomplete or inaccurate. Swift remains host-only.

The launcher bounds the snapshot to 4,096 files and a 32 MiB encoded request. It accepts at most 4 MiB of JSON matching known queries, target files and line ranges. A non-root worker runs with dropped capabilities, no new privileges, a read-only image, 256 MiB of writable scratch, 2 GiB of memory, two CPUs, 128 processes and a 120-second timeout. The disposable source copy lives in scratch. Cancellation requests forced removal by container ID. A process crash or daemon outage can leave containers behind. Check `docker ps -a` after an abnormal shutdown.

After provisioning, run the end-to-end check from the trusted Reviewable tree.

```sh
cargo test --locked --lib resolves_cross_file_reference_in_docker -- --ignored
```

It requires an actual cross-file link. A setup failure must fail this test. The [design review](trust-and-sandboxing.md) describes residual risks and longer-term work, including stronger VM boundaries and isolating host parsers.
