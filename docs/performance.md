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
