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
