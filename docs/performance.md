# Measuring interactive workloads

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
| `REVIEWABLE_RA_QUERY_LIMIT` | Optional total number of Rust definition requests per snapshot. Unset, invalid or zero allows all eligible requests. A positive limit prioritizes unresolved calls and may omit later files. |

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
