# Windows CLI reconnect performance

Reviewable reads the executable through a 256 KiB buffer on Windows. It still
hashes every byte twice when restoring a saved Codex login. Startup reads only
the approval reference and model registry. It does no speculative CLI I/O.

## What the two checks protect

1. [Restore](../reviewable-ai/src/installation/preferences/login.rs) inspects
   the executable and checks its approval **before** reading the saved login.
2. After preparing an isolated home, the [launch worker](../reviewable-ai/src/worker.rs)
   invokes the [verification callback](../reviewable-ai/src/installation.rs)
   immediately before spawn. A credential prompt or slow setup can give an
   updater time to replace a file between the checks.

Both inspections open the file afresh and get the volume, file index and
SHA-256 digest from the same handle. A matching path, size and timestamp
cannot establish that bytes are unchanged. Matching content alone cannot
establish that the file is the original. No digest is shared across windows or
launches. This preserves the existing path and checkout checks and the existing
small interval between final verification and path-based process creation.
It does not make verification and process creation atomic.

## Windows measurements

[Benchmark run](https://github.com/LaunchPlatform/reviewable/actions/runs/53242345895)
on hosted x64 Windows runners. Preview means Cargo's `fast` profile. The
baseline already includes the SHA-256 preview optimization from PR #379.
The only change to the verifier is the read buffer. Values are medians of three
trials unless stated otherwise. Runners and storage vary, so compare columns
within each profile.

### Reconnect and app startup

The [Windows fixture](https://github.com/LaunchPlatform/reviewable/tree/7db465fcf6496fa514b6c8a4b754f41e24c3f79d/scripts/cli-bench)
uses a local CLI stub padded with 128 MiB and a synthetic user-scoped DPAPI
login. The timer surrounds saved-login restore including both checks,
process creation, initialization and stub account, quota and catalog replies.
Real service latency is additional. Each cold trial uses a fresh unbuffered
copy. The warm trial reconnects immediately. For preload, a separate fresh
copy is read once with a 256 KiB buffer before starting the reconnect timer.
This measures the best case where the read finishes before the user acts.

| Measurement | Preview before | Preview after | Release before | Release after |
|---|---:|---:|---:|---:|
| Cold reconnect | 3,959 ms | 453 ms | 4,088 ms | 526 ms |
| Warm reconnect | 323 ms | 254 ms | 286 ms | 236 ms |
| Reconnect after preload | 317 ms | 256 ms | 283 ms | 241 ms |
| Separate preload cost | 234 ms | 197 ms | 401 ms | 388 ms |
| Application startup | 379 ms | 369 ms | 216 ms | 197 ms |
| Peak working set at startup | 248,836 KiB | 248,432 KiB | 67,260 KiB | 67,008 KiB |

The startup probe measures the time from process launch through the first
UI layout with no checkout.
The harness polls a marker every 10 ms and samples the process peak working
set one second later. This includes initialization and excludes any CLI use.
It does not measure when the compositor displays the frame. Three trials
on hosted machines cannot resolve small startup differences. The baseline
runs first, so later launches may benefit from filesystem caching.

### File verification in isolation

The synthetic file is 128 MiB. Each verification measurement includes two
independent opens and full reads. A fresh `robocopy /J` destination approximates
a cold file without purging system caches. The warm trial immediately follows.
The preload trial uses another fresh destination, reads it once, then measures
the two checks separately. No user credentials or network calls are involved.

| Measurement | Preview before | Preview after | Release before | Release after |
|---|---:|---:|---:|---:|
| Cold verification | 2,567 ms | 416 ms | 2,531 ms | 349 ms |
| Warm verification | 241 ms | 180 ms | 240 ms | 181 ms |
| Read alone, also the preload cost | 2,233 ms | 312 ms | 2,051 ms | 159 ms |
| Verification after completed preload | 242 ms | 180 ms | 239 ms | 180 ms |
| Peak working set, warm verifier | 3,604 KiB | 3,860 KiB | 3,584 KiB | 3,848 KiB |

The largest improvement came from fewer small reads on cold storage.
Preloading saved 197–285 ms on the full cold reconnect
but would require reading the whole executable on launches where the user might
never use it. A warm reconnect already takes about the same time as a
preloaded one. Keeping reads on demand avoids contention, coordination and
invalidation work. The buffer is local to one inspection.

### SHA-256 without disk I/O

The standalone probe reads the file into RAM before starting the timer.
[sha2 0.10.9](https://docs.rs/crate/sha2/0.10.9/source/src/sha256/x86.rs)
uses runtime CPU detection on x86 and x64. The runner reported SHA, SSE2,
SSSE3 and SSE4.1, selecting the SHA instruction backend under the project's
default features. Forcing the software backend tests the fallback separately.
There is no global CPU target requirement. The Windows comparison uses
[.NET Framework SHA256Cng](https://github.com/microsoft/referencesource/blob/main/System.Core/System/Security/Cryptography/SHA256Cng.cs)
over Microsoft's BCrypt provider. The probe checks digests against CNG.

| Backend | Preview | Release |
|---|---:|---:|
| RustCrypto default | 1,647 MiB/s | 1,647 MiB/s |
| RustCrypto forced software | 339 MiB/s | 346 MiB/s |
| Windows BCrypt via CNG | 1,730 MiB/s | same independent measurement |

In a single trial without the preview package override, one 128 MiB pass took 3,673 ms
(35 MiB/s) even on this SHA-capable CPU. Keep the override. The normal
optimized Rust path took about 78 ms against 74 ms for BCrypt. The small
difference does not justify a second native implementation.

### Reproduce the file and memory benchmarks

From the repository root on Windows x64, run the following with the pinned
Rust toolchain, Windows PowerShell 5.1 and Robocopy available.

```powershell
powershell.exe -NoProfile -File scripts/cli-bench/run.ps1
```

The script uses a temporary Cargo project and a synthetic file. It reports
the CPU capability even on forced-software trials. Working-set figures sample
the benchmark child process every 5 ms and exclude the parent PowerShell
process. The RAM test deliberately holds the whole fixture. Reviewable uses
streaming reads. For real sessions see [startup timings](diagnostics.md).
