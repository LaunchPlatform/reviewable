# Timing local pull request files

Run from the workspace root on an otherwise idle machine. Use a release build, the pinned toolchain and one benchmark thread.

```sh
cargo test --release --locked --lib rust_review_first_color -- --ignored --nocapture
cargo test --release --locked --lib rust_highlight_latency -- --ignored --nocapture
cargo test --release --locked --lib rust_review_navigation -- --ignored --nocapture
REVIEWABLE_CACHE_DIAGNOSTICS=1 cargo run --release --locked -- /path/to/checkout
```

The last command streams best-effort timings to local stderr via the existing bounded queue. It accepts static labels and durations only. Keep this off for benchmark comparisons. Durations overlap across jobs and nested stages. Event labels such as hits and misses are counters, so ignore their durations. A busy queue can drop events.

| Question | Signals |
| --- | --- |
| Did prediction help? | `prediction-miss` for a wrong explicit prediction, `prefetch-in-flight` for an unfinished document, `prefetch-hit` for a resident document installed speculatively, `document-hit` for other resident documents, `document-miss` otherwise. Repeat visits can hit the same prefetched document. |
| Where did the time go? | `queue-visible`, `queue-prefetch`, `queue-analysis`, `git-read` per blob, `diff` including possible `diff-memory-hit`, `diff-parse`, `parse`, `queries-and-spans`. |
| What was reused? | `viewer-hit`, `colors-memory-hit`, `colors-hit`, `colors-disk-lookup` including `colors-decode-validate`, and `colors-disk-hit`. A document miss may still reuse either blob. |
| What reached the user? | Selection through `first-text-frame`, `first-color-frame` (visible token-bearing row), and `highlight-finished-frame` (all side jobs settled, including unsupported inputs). `layout-paint` covers preparation and egui painting per pending frame. These stop before GPU presentation. Plain files may never emit a color event. |
| What was abandoned? | `document-superseded`, `prefetch-cancelled`, `switch-superseded` describe elapsed time at abandonment, including queue time. They are not CPU samples. |

The first benchmark measures 20 independent session loads per size, from local Git through egui at 1200 × 800, then a fresh viewer over the same prepared document. It uses the original repeated-function Rust workload with one edit, including a case near the 1,000,000-byte Git document limit. The smaller model indexing limit does not cap the Git blob color path. The single-side benchmark isolates syntax from rendering.

The navigation trace uses twelve local files, a temporary review store and the actual selection, worker and painting paths. J/K advances every 50 ms. Fixed shuffled jumps and repeated visits have 250 ms dwell. Ready counts include all resident documents. Latency percentiles include only observed frames, so compare counts first. The polling interval and frame cost limit resolution. No network, remote review or checkout modifications are required.

## Visible Rust rows

Each side has a mailbox scoped to its current document job. After painting, the viewer sends the latest visible source line interval, using head lines for unified views and independent source coordinates for split views. The worker parses the complete blob, including text above the viewport. It runs the same grammar queries against the root in a byte window with 32 lines of overscan on each end, then services scrolling between batches of 1,024 captures. Windows over 128 KiB defer to the full result.

Only the latest sparse window is retained per running side. The UI never waits for it. The complete result always wins, and only complete results feed the normal caches and minimap. A cold full parse is still necessary. Narrow queries add CPU work and are useful only when they beat completion.

## Reusing Rust revisions

The head is the starting point because unified reviews show it first. A base worker looks for a shared prefix and suffix in the two immutable UTF-8 blobs. One exact byte and point edit covers the difference, including any unchanged text between scattered edits. The worker edits a clone of the head tree before parsing the base. It never holds the base parse lock while obtaining the head. Identical identities share one paint job. Language changes, small files (under 32 KiB), head trees with errors and replacements spanning more than a quarter of the shorter file use the independent path. These are conservative heuristics.

The query still covers the entire resulting tree. A lexical change can affect arbitrarily distant lines. The viewport and full cache continue to use the target blob's identity.

```sh
cargo test --release --locked --lib rust_revision_latency -- --ignored --nocapture
cargo test --release --locked --lib --no-run
# Replace TEST_BINARY with the executable printed above. On Linux compare peak RSS.
/usr/bin/time -v TEST_BINARY rust_revision_memory --ignored
REVIEWABLE_BENCH_REUSE=1 /usr/bin/time -v TEST_BINARY rust_revision_memory --ignored
```

The latency test times the second parse (including the edit and tree clone), compares spans against an independent parse outside the timed section and reports five-sample medians. The rename row measures the incremental primitive. Actual identical review sides skip the second paint job. The memory test retains two trees in a fresh process. It does not measure the rest of the GUI.

## Adaptive preparation

The four-document target window and 80 ms hover dwell are unchanged. The diff worker delivers text as soon as it can. A separate low-priority slot warms one installed document in target order and checks memory before doing any parsing. Document ids scope the completion list and abandoned workers lose their response channels. A second selection within 160 ms pauses syntax speculation until 160 ms after the last selection. On systems reporting at most two logical CPUs, only diffs are prefetched. These thresholds are policy choices, not measured optima.

Speculative parsing bypasses the normal foreground parse mutex. Complete immutable results can race to fill the same cache entry. Grammar compilation and queued writes also run outside shared initialization gates. This can duplicate CPU work on a race. Compare `syntax-prefetch-finished` and `syntax-prefetch-cancelled` separately from document preparation.
