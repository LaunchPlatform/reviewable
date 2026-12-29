# Measuring interactive workloads

For live UI timings, flame graphs and repaint investigations, see [Profiling Reviewable’s UI](ui-profiling.md).

Run the benchmarks on an idle machine from the repository root. Use the same compiler, hardware, power settings and profile for the base and proposed change.

```sh
cargo test --release --locked --lib perf_ -- --ignored --nocapture --test-threads=1
```

Each workload reports the minimum, median and maximum of seven samples in microseconds. Compare medians across repeated runs. Record the commit and machine alongside the output. These tests check result counts or the initial diff on every sample. Timing thresholds would be unreliable on shared runners.

- The command panel ranks 50,000 matching paths and retains 40 results.
- Find scans 100,000 lines and captures 200,000 hits.
- Repository loading prepares the initial diff, metadata and file catalog for a branch with 500 added files.
- Indexing uses a separate 50-file Rust fixture. Cold indexing uses a fresh model cache per sample. Warm indexing reuses the last populated cache. The OS page cache stays warm in both cases.

These timings exclude UI rendering, debounce delays and compilation. Measure frame latency separately with a profiler while navigating the app.

## Opening a checkout and indexing symbols

Use a fixed checkout as input. The runner builds Reviewable once and launches a fresh test process per sample. Install Python 3.10 or newer and `psutil` in your Python environment.

```sh
python -m pip install psutil
python scripts/benchmark-index.py /path/to/checkout --threads 1 4 0 --runs 3 --output results.json
```

Add `--trust-rust` only for a trusted checkout. This permits rust-analyzer and Cargo to run in that checkout and requires rust-analyzer on the host. It does not change the saved project trust setting. Use `--debug` for a faster build when checking the benchmark itself.

- **cold** opens the Git session and builds the worktree index with an empty private Reviewable cache. The operating system page cache and Cargo caches are left alone.
- **warm** repeats the open with the populated cache. No in-process state carries over.
- **warm+rust** repeats the warm open, starts a fresh rust-analyzer, queries definitions and applies the links. The JSON separates loading, querying and applying. The query measurement includes checkout revalidation. The runner waits for the hover server to shut down after recording elapsed time.
- Elapsed seconds exclude compilation, test process startup and rendering. The runner samples CPU seconds and resident memory for the test process and descendants every 20 ms. Average cores are sampled CPU seconds divided by process wall time. Peak MiB sums simultaneous resident sets, which may count shared pages twice. Short-lived processes or peaks between samples can be missed.
- A source archive without a `.git` entry skips the Git session step. The runner reports skipped files and truncation, and fails on inconsistent coverage counts. Compare the same checkout and query budget across builds. Compare medians, including CPU time and memory alongside wall time.

### Worker settings

Set these environment variables before launching Reviewable. Both thread settings default to the available logical CPU count minus one, with a minimum of one and maximum of 16. Positive overrides are capped at 64. Zero or an invalid value selects automatic sizing. For 32 logical CPUs the default is 16 workers per stage. The benchmark's `--threads` overrides both settings for each trial, with 0 selecting automatic sizing.

| Variable | Effect |
| --- | --- |
| `REVIEWABLE_INDEX_THREADS` | Maximum workers for file models, Rust parsing, method resolution and reference highlighting per indexing job. Git reads stay on the coordinator. |
| `REVIEWABLE_RA_THREADS` | rust-analyzer worker setting. The client keeps up to twice this many definition requests in flight. The server and Cargo can also use auxiliary threads. |
| `REVIEWABLE_RA_PRIME` | Set to 1 to warm rust-analyzer caches in parallel or 0 to skip warm-up. Automatic warm-up uses the analyzer thread setting when it is at least 3 and there are at least 1,000 queries. This can use more memory and delay the first query while speeding up the complete run. |

Rust requests are deduplicated by source location. Lifting the old separate budgets for calls and other names does not expand the file size or snapshot limits, enable build scripts or procedural macros, or change SourceKit-LSP. Use `REVIEWABLE_CACHE_DIAGNOSTICS=1` to see stage timings on stderr in the app.

### Full-coverage development sample

One debug-profile sample per phase on Linux with a four-CPU quota and Rust 1.99.1, using a clean Git fixture made from `b021e44`. The baseline was audited master `914facf` with the same benchmark harness and both Rust query budgets lifted. The revised run used four workers and automatic priming. Both indexed 228 files and 44,514 symbols, sent 26,808 definition queries, received 14,675 local links and applied 12,187 targets. The benchmark copies the index when applying links to preserve the syntax snapshot as the app does.

| Phase | Elapsed before → after | CPU seconds before → after | Peak MiB before → after |
| --- | ---: | ---: | ---: |
| Cold open | 32.17 → 12.81 s | 32.14 → 35.42 | 317 → 377 |
| Warm open | 11.28 → 4.77 s | 11.29 → 10.26 | 309 → 369 |
| Warm open including Rust | 54.55 → 35.45 s | 54.83 → 67.68 | 3,728 → 4,223 |

The Rust run traded additional CPU time and memory for shorter elapsed time. Workspace loading rose from 3.01 to 11.97 seconds while querying fell from 39.05 to 17.42 seconds. Stock master queries fewer locations. Measure release medians on the target machine before choosing overrides.

## Comparing revisions

`perf_comparison_index` builds two 50-file Git indexes in display order.
One file changes. Every sample checks both symbol sets and proves that 49
paths share the same in-memory file model. The warm run also checks that both versions of the
changed file have archives. Cold means a new model-cache directory per sample.
Compiled highlight queries are shared for the lifetime of the process.

For a correctness check against the repository history, run
`cargo test --locked --lib open_kind_on_original_review_commit -- --ignored`
in a clone containing `bceb62f`. The normal suite uses a self-contained Git
fixture and works in a shallow clone.

### Development measurements for #89

Seven-sample medians in milliseconds on the same four-CPU Linux workspace
with Rust 1.99.1 and the debug test profile. These are smoke measurements.
The machine also ran compilation during part of the baseline, so use the
release procedure above for a controlled performance comparison.

| Workload | #75 at 603c388 | Revision-aware indexing |
| --- | ---: | ---: |
| Load 500 added files | 33.5 | 33.5 |
| Worktree index, cold | 4,204 | 24.1 |
| Worktree index, warm | 4,550 | 7.3 |
| Both Git revisions, cold | — | 38.3 |
| Both Git revisions, warm | — | 20.6 |

The baseline compiled highlight queries per file even on archive hits.
The revised implementation compiles each built-in language's primary
queries once and builds references after project resolution. The benchmark
excludes language servers, UI frames and compilation. Measure large projects
and peak memory with both providers before considering speculative indexing
of additional revisions.

## Windows PR snapshot replay

Run from a checkout containing the pinned Git object. Only pass `--trust-rust` for
a revision you trust. It authorizes an offline language server and Cargo for this
run and does not change the saved repository or author grants.

```powershell
$env:REVIEWABLE_CACHE_DIAGNOSTICS = "1"
python scripts/benchmark-index.py . --pr-head e3dd4b347d23674678bfa2daaba18f567cc778b3 --threads 0 --runs 3 --trust-rust --timeout 75 --output target/pr190.json
```

For independent settings use `--threads 16 --ra-threads 24`. The first
option sets both budgets and the second overrides just rust-analyzer.
On Windows the runner isolates temporary files per sample so a timed-out
process cannot strand the private PR tree.

This replays the part after GitHub details, object fetching and comparison.
The UI checks its Git store for the revisions, fetches missing objects, resolves
the base and prepares changed files. Each side can supply diff text. Project
analysis indexes the selected head or commit once, including unchanged sources.
The replay reads the committed tree through `pulls::tree::load`, runs
`SymbolIndex::reviewed_tree`, writes the same private snapshot and runs the
same checked Rust provider and semantic replacement. It excludes HTTP, UI
frames, job scheduling and Git transport. It models persistent retention with
a private cache. Session-only reviews skip persistent file-model reuse.

The clock starts before the Git tree read. Each sample uses a new process.
`read_s` covers the revision read. `syntax_s` includes model loading, projection,
module resolution and the textual call graph. Their sum approximates navigation
readiness. `load_s` includes materialization, validation, process lookup, initialize,
didOpen and the workspace wait. `hover_s` measures the first inferred signature
from the start, including all preceding stages. The probe requests the first
`let mut event` declaration in `src/ui/hover_toolbar.rs` at query start and checks
`Option<HoverToolbarEvent>` on #190. It excludes pointer debounce and painting.
`queries_s` includes the interactive request and final revalidation. `apply_s`
includes cloning the retained syntax index, applying links and rebuilding the graph.
Elapsed time excludes shutdown. Sampled process metrics include shutdown.
Windows process I/O includes pipes and cached transfers. It cannot measure
physical NVMe traffic or attribute delays to antivirus.

### Interpreting the status

The PR status **Analyzing Rust types** covers snapshot preparation through result
publication. The fixed status bar and Zen overlay show provider stages and
definition counts. Repaints for intermediate counts are limited to about 10 Hz.
Syntax navigation stays available. After workspace loading, an interactive
request stops new bulk submissions. Outstanding definitions drain before the
hover reads the connection, so neither consumer loses replies. A stuck definition
can still delay a hover up to its 20-second deadline. The same bounded queue
and server continue after enrichment. All eligible definition sites still run
by default. Repeated spellings can resolve differently across scopes and receivers.

The review context is keyed by PR number and revision. Polling the same context
does not restart a running or completed job. A dependency tab can park one
trusted context. A new revision, cancellation or trust loss drops the relevant
receivers. The worker monitors cancellation during server I/O. The server owns
the temporary directory until shutdown. Only regular Rust source, Cargo manifests
and lockfiles are written. PR toolchain files and Cargo configuration remain
excluded. Build scripts and procedural macros stay disabled.

PR workspaces prefer the already installed Reviewable build pin when its analyzer
and standard library sources are present. Otherwise normal host lookup applies.
Set `REVIEWABLE_PR_TOOLCHAIN=default` to use host selection, including when a
newer Cargo is needed. This choice does not change checkout toolchain selection.
`REVIEWABLE_RA_WINDOW` overrides the default of twice the worker count, up to
128. For the original machine, try 16 index
workers and 24 analyzer workers with automatic priming and no query limit.
Automatic worker sizing remains capped at 16 for general use.

With diagnostics enabled, capture stderr locally. Match Unix millisecond
timestamps, process and worker thread IDs, server PID, initialization settings,
quiescence, cache counters and periodic request summaries. Percentiles are
microseconds from submission to processing a matched response, including
server queueing. Final abandoned requests are distinct from server cancellations.
A five-second silence during a response wait prints a warning. The metrics
contain no source text, credentials or file paths. Other build tools may print
local paths. Inspect output before sharing.

### Ryzen 9 7950X, Windows x64, 96 GB, NVMe

The live 0.2.0 debug session at `e3dd4b3` ran a single rust-analyzer 1.92.0
from the default stable toolchain in the private snapshot. The checkout selected
1.99.1. All 254 files in the live snapshot matched the corresponding Git blobs at
`e3dd4b3` byte for byte. The two Git HEAD probes bracketing provider work were 266 seconds apart.
The analyzer had accumulated 644 CPU seconds and was idle when sampled, consistent
with retained hover service. Offline host-filtered Cargo metadata succeeded for
417 packages with both toolchains. An unfiltered offline probe lacked a cached
crate. It did not establish a failure of the host-specific load.

Release replay of `e3dd4b3`, 370 tree entries, 261 indexed files, 48,855 symbols,
247 open Rust documents. Elapsed, CPU and hover are seconds. RSS and process
I/O are MiB. Counts are returned links and applied targets.

| Implementation | Queries | Elapsed | Hover | CPU | Cores | Peak RSS | I/O | Links | Applied |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Master 6370d47, warm | 4,000 | 69.78 | gated | 74.7 | 1.06 | 3,847 | 550 | 1,378 | 1,050 |
| Master with both Rust budgets raised | full | >360 | gated | | | | | | |
| PR original, cold | 29,877 | 278.06 | gated | 707.4 | 2.54 | 4,726 | 569 | 14,738 | 12,442 |
| PR with toolchain change alone, warm | 29,877 | 17.15 | gated | 69.1 | 3.91 | 3,599 | 600 | 15,839 | 13,132 |
| Improved automatic, warm | 29,877 | 18.45 | 10.69 | 71.1 | 3.76 | 3,613 | 600 | 15,839 | 13,132 |
| Improved 16 index / 24 analyzer, warm | 29,877 | 16.26 | 10.13 | 71.4 | 4.32 | 3,623 | 601 | 15,839 | 13,132 |

The last two rows are medians of three. Automatic totals were 18.62, 18.45
and 16.49. The 24-worker totals were 15.98, 16.40 and 16.26. Historical builds
used the same replay adapter without the interactive probe. Master full used
100,000 for each of its 2,000-site budgets and timed out with about 348 analyzer
CPU seconds. Historical rows are individual diagnostic runs. Some trials
overlapped builds or other tests, so small differences are uncertain. The
original cold syntax cost was 2.21 seconds. The main difference was in
definitions, 264.20 seconds versus a median 8.94 including hover. This comparison
changes the analyzer and matching Cargo/sysroot together. It does not isolate
an upstream commit. Higher coverage counts alone cannot prove target identity.

Automatic median cold and warm tree plus syntax times were 2.67 and 1.32 seconds
(262 cache misses then 262 hits including the tree). Replaying #190, #194
(`f2dc869`) and #190 with one cache took 1.39, 2.13 and 1.27 seconds for syntax.
The middle run reused 244 entries. This tests cache reuse across fresh opens.
Separate UI tests cover parked tabs, changing revisions and trust revocation.

Automatic load, query and apply medians were 7.79, 8.94 and 0.25 seconds.
All three runs peaked at 32 pending with zero failed, cancelled or timed out.
The middle run reported 3,288 replies/s, p50 3.79 ms, p95 24.25 ms, p99
50.52 ms and maximum 465 ms. The aggregate CPU average hides parallel bursts
and serial or waiting phases. Requested thread counts are initialization settings,
not an assertion that every thread is saturated.

Exploratory warm syntax seconds at 1, 4, 8, 16, 24 and 32 workers were
3.94, 1.68, 1.30, 1.16, 1.16 and 1.10. Toolchain-only trials took 23.24 seconds
with one analyzer worker and 4,000 sites without priming, 19.23 with four
workers and 10,000 sites with priming, and 19.00 with eight and full coverage.
At 16 workers disabling priming cut load to 3.16 seconds but raised full elapsed
to 25.27. Priming with only 4,000 sites took 10.69 seconds and applied just
482 targets. Master picks a different subset. A preliminary 32-worker interactive
run took 16.91 seconds. At 16 workers windows of 8 and 64 took 24.66 and 19.27
seconds during builds. These are screening measurements, not independent
estimates of each parameter's effect.

### Final interleaved sweep on the same machine

With builds stopped, I repeated each analyzer setting three times in rotated
order using the same warm cache, 16 index workers, automatic priming and full
coverage. Each run started a new process, checked the inferred toolbar type
and processed 29,877 replies with no errors, cancellations or timeouts.
All nine runs returned 15,839 links and applied 13,132 targets.

| Analyzer workers | Peak pending | Hover median (s) | Total median (s) | Total range (s) | CPU (s) | Cores | RSS (MiB) | Process I/O (MiB) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 (automatic) | 32 | 9.57 | 16.26 | 15.68-18.82 | 62.64 | 3.75 | 3,612 | 600 |
| 24 | 48 | 9.22 | 14.38 | 14.05-18.47 | 66.77 | 4.37 | 3,524 | 601 |
| 32 | 64 | 9.26 | 13.56 | 13.31-16.19 | 66.25 | 4.71 | 3,541 | 601 |

The last repetition of each setting was slower. The ranges overlap. For this
7950X, 24 workers left room for other work with essentially the same first
hover as 32. For shortest bulk time try 32. The 16-worker default met the
interactive and full-analysis goals here. Its median load, definition and
application times were 7.08, 7.76 and 0.26 seconds. The no-priming interactive
screening run took 25.51 seconds to show the same type despite an earlier
workspace-ready notification.

## Progressive Rust resolution

The default on 0f51a92 already sent all eligible requests. This change retires
the optional `REVIEWABLE_RA_QUERY_LIMIT` override too. Use `REVIEWABLE_RA_WINDOW`
to limit outstanding work. A trusted workspace still starts with the syntax
index. The worker checks the checkout before sharing the interactive client,
before each intermediate publication and again at completion. PRs keep using
their own temporary Rust project. Build scripts and procedural macros stay off.

One inventory is keyed by file and byte. The worker promotes the visible file
and calls spelling the open path's target, reserving every fourth dispatch for
the original order (unresolved project functions first). Spelling only affects
scheduling. A link still needs an unambiguous server reply and a unique indexed
declaration. Interactive hovers interrupt background dispatch on the same
connection. The reader parks at most one reply per pending definition while
serving a hover. A transient cancellation gets one retry with a fresh ID.

The worker drains the window and publishes cumulative snapshots after about
128, 1,024 and 8,192 accepted local links, continuing at eightfold intervals.
For sparse results the first checkpoint also fires after 2,048 completed
positions if any links are available. Both thresholds grow together.
The final result includes all successful replies. Each checkpoint rebuilds
the graph and references together. More frequent copies cost memory and delay
the next request. Progress notifications are throttled separately. Switching
trust or revision drops the job's receiver and cancels the worker.

### Frozen self-audit

The independent audit in PR #330 uses references from Rust function declarations
as the comparison set. Keep the same JSONL and 0f51a92 export across builds.
The 330 workspace files include reviewable-ai. The full archive index also
contains demo and experiment files. The comparable subset includes 25,172
uses and 20,868 call sites. Disagreements with rust-analyzer need individual
review. Neither a reference nor a matching name alone proves a call.

| Configuration | Caller matches | Missing | Different | Unique definition matches | Reference membership |
| --- | ---: | ---: | ---: | ---: | ---: |
| Syntax | 16,034 | 4,812 | 22 | 18,116 | 18,513 |
| Master | 20,825 | 21 | 22 | 24,637 | 25,119 |
| Master with explicit zero limit | 20,825 | 21 | 22 | 24,637 | 25,119 |
| Progressive | 20,842 | 4 | 22 | 24,661 | 25,143 |

| Configuration | First semantic publication (s) | Complete (s) | Peak RSS (MiB) | Peak CPU (%) |
| --- | ---: | ---: | ---: | ---: |
| Syntax | — | 59.13 | 549 | 246.7 |
| Master | 124.89 | 125.39 | 5,632 | 303.8 |
| Master with explicit zero limit | 137.09 | 137.37 | 5,644 | 314.8 |
| Progressive | 67.83 | 142.11 | 5,785 | 301.7 |

Each run indexed 363 files (345 Rust), skipping none. Syntax sent zero
requests. All three server runs issued and received 45,830 of 45,830 eligible
requests, with at most six pending, zero timeouts and zero failures.
Master classified 899 empty responses, 822 multiple destinations and 20,206
external or invalid results. Both master runs accepted 23,903 local links and
applied 20,242. Progressive accepted 23,903 and applied 20,309. The remaining
3,594 lacked a unique matching indexed target. The aggregate analyzer rejection
split was measured on master with the audit instrumentation.

The independent uses with ambiguous, missing or different definitions were
1,594 / 5,341 / 121 for syntax, 456 / 16 / 63 for both master runs and
449 / 0 / 62 for progressive. Reference membership counts an expected site
even if additional references are present.

* Syntax missed 3,828 method calls, 271 qualified calls, 692 bare calls
  and 21 callbacks. Master recovered 4,791 sites.
* Master still missed 16 method calls and one qualified call. The server
  supplied a local link but projecting to a line lost the distinction between
  a function and its same-named parameter, for example `fn ui(&self, ui: …)`.
  Using the exact name column when needed recovered all 17. The progressive
  scheduler alone had the same coverage as master.
* The last four are callback arguments outside the selected query set.
  They are `then(build)` in diagnostics.rs, `skip_dir` in git/snapshot.rs,
  `LazyLock::new(mermaid)` in stories/annotations/diagrams.rs and
  `and_then(before_path)` in text_view/mod.rs. Three have a unique definition,
  one is ambiguous. Passing a function value does not guarantee invocation.
  No comparable missing caller was attributable to request exhaustion or
  a missing server reply. The inventory cannot quantify sites the server
  itself failed to discover.
* All four runs disagreed at 16 bare, two qualified and four method sites.
  The progressive disagreements involve annotation-story `click` helpers and
  reviewable-ai forwarding functions. The four method sites include both
  the expected and a competing edge. These count against correctness.

Single uncached debug samples on Linux with four CPUs, Rust 1.99.1, three
analyzer workers and concurrent compilation. Time starts before indexing and
ends after shutdown, excluding scoring. The progressive worker exposed 121,
993 and 7,480 applied targets at 67.83, 79.74 and 135.08 seconds before
final publication at 141.67 seconds. These are index availability times.
They do not measure frame latency. Sampling the process tree every 250 ms
includes scoring, may count shared memory twice and uses 100% per core.
The earlier result came with higher peak memory and a longer complete run.
Use repeated isolated samples for throughput comparisons.

#### Repeating the progressive measurement

Run [the audit instructions](https://github.com/LaunchPlatform/reviewable/blob/fd4545da13e04a7e5aa80c0257cfc7e61b2bb696/docs/rust-coverage.md)
at the linked revision first. In the same shell, set `progressive` to the
revision under test. The following creates a disposable instrumented checkout.
The probe retains the latest preview and focuses a representative file and
call target throughout. Reuse the existing archive, trust grant and inventory.
Use the same resource sampler with the new binary.

```bash
git worktree add --detach "$run/instrumented" "$progressive"
cd "$run/instrumented"
git show fd4545da13e04a7e5aa80c0257cfc7e61b2bb696:src/symbols/audit.rs > src/symbols/audit.rs
python3 - <<'PY'
from pathlib import Path
p = Path("src/symbols/audit.rs")
s = p.read_text()
old = "let (result, client) = provider.run(Workspace::Checkout(&root, None), &cancel, |_| {});"
assert s.count(old) == 1
p.write_text(s.replace(old, """
let mut live = None;
let (result, client) = provider.run_interactive(
    Workspace::Checkout(&root, None), &cancel, |_| {},
    |client| client.focus.update("src/analysis.rs", "query_definitions"),
    Some(crate::analysis::schedule::Sweep { publish: &mut |batch| {
        let mut preview = index.clone();
        preview.replace_semantic(AnalyzerKind::Rust, batch);
        println!("preview {} {:?}", preview.semantic_target_count(), start.elapsed());
        live = Some(preview);
        Ok(())
    }}),
);
"""))
PY
probe
```
