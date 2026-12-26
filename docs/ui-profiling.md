# Profiling Reviewable's UI

Start with the terminal readout while scrolling. If one column is expensive, use a CPU flame graph to find the functions inside it. If the UI numbers look good but motion still stutters, measure presentation on the target machine.

[Jump to the live readout](#live-readout) · [Compare tools](#choosing-a-tool)

## What the measurements showed

On a small settled file, **the center accounted for 30% of sampled UI CPU work**. The top panel and status bar together accounted for 35%. I would check the menu and context header on a representative diff before optimizing the editor or hiding the sidebar.

[Open the interactive flame graph](ui-flamegraph.svg) directly in a browser to zoom into a stack or search for a function. The widest blocks contain the most CPU samples. Read from the bottom up. Child time is included in the parent. Left to right does not represent time.

![CPU flame graph of Reviewable painting a settled file](ui-flamegraph.svg)

| Region | CPU samples under paint_ui | Share |
| --- | ---: | ---: |
| Center including tabs and document | 153 | 29.8% |
| Context column | 110 | 21.4% |
| Top panel | 110 | 21.4% |
| Status bar | 69 | 13.5% |
| Sidebar, visible for half the run | 30 | 5.8% |
| Other UI work | 41 | 8.0% |

The project menu appeared in 99 samples and the context sessions header in 92. Those are inclusive counts. A good next experiment is to compare continuous scrolling with the context pane open and collapsed, then profile the header's text layout and button construction if its share stays high. This sample alone does not show that drawing those controls was unnecessary.

**Reading the live numbers.** In the final run with the other checks finished, the second and third one-second windows had the sidebar visible. Here is the third window.

```text
UI 50.0 fps 50 frames/50 passes | p95 ms total 6.36 sidebar 0.98 center 2.16 context 1.83 top 1.79 status 0.93 | max 84.15 | over 60/120 Hz 1/1 | top request none | dropped 0
```

The 6.36 ms p95 fit within 8.33 ms, yet a single 84.15 ms outlier exceeded both deadlines. Check the maximum and counts alongside p95. The second window had an 8.93 ms p95. The first included startup and peaked at 313.16 ms. These noisy elapsed timings can include host scheduling delays. They do not establish a release performance target or explain the outliers.

**Idle behavior.** The test forced 180 frames with the sidebar shown and another 180 with it hidden. egui returned an immediate repaint delay on 0 and 2 frames respectively. Both the instrumented run and the separate CPU capture showed that pattern. The existing idle test also passed with the metrics enabled. There was no evidence of a sustained immediate repaint loop in this fixture. A zero delay measures scheduling, not which pixels changed.

**File switching.** In a separate unoptimized run of the existing local PR benchmark, the first text frame made the 50 ms deadline only 7 times in 22 rapid jumps. Look at the deadline counts first. The p95 excludes missed selections.

| Navigation | Dwell | Text within dwell | First text p95 when observed | Color within dwell |
| --- | ---: | ---: | ---: | ---: |
| Rapid J/K | 50 ms | 7/22 | 28.5 ms | 0/22 |
| Shuffled | 250 ms | 19/20 | 225.4 ms | 6/20 |
| Repeated | 250 ms | 20/20 | 34.7 ms | 5/20 |

The repeated sequence had a document ready at selection on 18/20 visits, compared with 0/20 shuffled visits. The sequences visit different files, so this is a lead for cache and preparation profiling, not a controlled estimate of cache benefit. Repeat the [release benchmark](file-switch.md) before making product decisions.

### How to reproduce

The measurements used Linux x86-64, four CPU quota, Rust 1.99.1, base revision `a2a4e2e` plus local instrumentation, and the unoptimized test profile with debug symbols disabled. The settled-file fixture drives a 1280 × 800 egui view with one source line, a 16 ms sleep between iterations and a few startup frames. The harness controls the cadence. No native window, GPU or display was measured.

```sh
REVIEWABLE_UI_METRICS=1 cargo test --locked --lib settled_file_frames -- --ignored --nocapture
REVIEWABLE_UI_METRICS=1 cargo test --locked --lib invisible_background_waits_do_not_spin
cargo test --locked --lib rust_review_navigation -- --ignored --nocapture
```

Samply declined to record at this host's Linux perf access level of 2. The alternative below uses [gperftools](https://github.com/gperftools/gperftools/blob/master/docs/cpuprofile.adoc) on Linux with libprofiler installed. The first command uses Python 3 to pick the test binary from Cargo’s JSON output. Leave the metrics environment variable unset.

```sh
TEST_BINARY=$(cargo test --locked --lib --no-run --message-format=json | python3 -c '
import json, sys
print(next(m["executable"] for m in map(json.loads, sys.stdin)
           if m.get("executable") and m["target"]["name"] == "reviewable"))')
CPUPROFILE="$PWD/ui.prof" CPUPROFILE_FREQUENCY=500 LD_PRELOAD=libprofiler.so.0 \
  "$TEST_BINARY" settled_file_frames --ignored --nocapture
google-pprof --collapsed "$TEST_BINARY" ui.prof > ui.folded
flamegraph.pl ui.folded > full.svg
```

The [FlameGraph](https://github.com/brendangregg/FlameGraph) example above focuses on 513 of 585 samples containing `paint_ui`. I symbolized the executable with `nm -nC` and cross-checked the count with google-pprof. The graph folds away framework calls and closures, labels the panel and column branches, shortens generic names and hides blocks under 1%. The commands produce the full graph. The capture preceded the addition of separate top and status timers. Sampling overhead and debug builds can change the distribution.

## Live readout

Open **Settings → Diagnostics** and check **Record UI metrics for this session**. Exercise the view for a few seconds. Return to Diagnostics and use **Copy latest metrics** to copy the most recent completed one-second summary. The button becomes available on the next UI pass after the first summary. For a continuous record, follow stderr while you interact. Navigating back to Settings can itself contribute frames.

Uncheck the box to stop recording without restarting. The worker disconnects and the last completed summary stays available until you start again or exit. An unfinished window can be lost. Starting again clears the previous summary. The checkbox is independent of the log level and never saved to disk. With recording off there are no timer reads, repaint-cause copies or sample sends. After the first recording, an idle egui output hook remains registered.

To include startup frames, set `REVIEWABLE_UI_METRICS=1` before launching. The checkbox can still stop recording. Unset the variable for future launches to start with recording off. From the repository root, run this in a shell with Rust 1.99.1.

```sh
REVIEWABLE_UI_METRICS=1 cargo run --release --locked --bin reviewable -- /path/to/checkout
```

On Windows, **Copy latest metrics** works without a console. For live terminal output in PowerShell, use a build with a console attached. Reviewable uses the Windows GUI subsystem in release mode. The fast profile retains debug assertions, so use it for investigation and confirm presentation timing on a release build with PresentMon.

```powershell
$env:REVIEWABLE_UI_METRICS = '1'
cargo run --profile fast --locked --bin reviewable -- C:\path\to\checkout
Remove-Item Env:REVIEWABLE_UI_METRICS
```

After opening a local file, wait for initial jobs and animations to settle. Leave the pointer still for ten seconds, scroll continuously for ten seconds, then stop. Repeat with the sidebar hidden and with the context pane open. Keep the window size, zoom, file and scroll speed consistent.

| Signal | Interpretation |
| --- | --- |
| fps | Observed egui frames per second in a roughly one-second window starting with a sample. A partial second of activity lowers this number. It measures UI activity, including input and animations. Only a presentation tool can tell how many frames reached the display. |
| frames / passes | egui can retry layout in a frame. The first pass sets the frame’s reporting window using its capture time. Retries share that frame’s budget even across a window boundary. Extra passes are worth investigating if frequent. |
| p95 ms | 95% of observed frames took at most this long in each region. Total covers `ReviewApp::paint_ui`, including setup, overlays and command handling. Separate timers cover the three columns, top panel and status bar. Center includes internal pages or the file view. A skipped column contributes zero. Each percentile may come from a different frame, so don't add or subtract them. |
| max and over 60/120 Hz | Worst total and counts exceeding 16.67 / 8.33 ms. These are **shared** frame deadlines. For example, a 5 ms center consumes 30% at 60 Hz or 60% at 120 Hz. Leave time for logic, tessellation, submission, GPU and presentation. No universal per-widget limit applies. |
| top request | Most frequent previous-pass egui repaint request site and count. Resolve app locations relative to `src/ui/`. External sites are grouped by line only. Requests can be delayed or coalesced. Input and OS events can wake the app without a recorded request. |
| dropped | Samples lost by the bounded queue. Repeat a capture with drops. |

This opt-in worker writes local stderr summaries. It never requests a repaint. Silence after the last window is healthy when idle. Closing the process can lose the final partial window. Timings are elapsed time on the UI thread and include stalls. They exclude `App::logic`, the copy menu outside `paint_ui`, and the rendering backend. Keep instrumentation off for final comparisons.

## Choosing a tool

| Question | First tool | How to use it |
| --- | --- | --- |
| Which call stacks cost CPU? | [Samply](https://github.com/mstange/samply) on Linux, macOS or Windows | Record the same interaction with symbols. In Firefox Profiler, select the busy interval and UI thread, open Flame Graph and follow the widest stacks. Check self time in Call Tree. Inspect worker threads separately. Width reflects samples in the selected range. |
| What happened in a single frame? | [Puffin](https://github.com/EmbarkStudios/puffin) with a separate viewer | A future option for named nested scopes and per-thread timelines. Add a feature targeting [profiling](https://docs.rs/profiling/1.0.18/profiling/)'s Puffin backend, enable scopes and advance once per frame. Keep any receiver local. The published [puffin_egui 0.30.0](https://crates.io/crates/puffin_egui/0.30.0/dependencies) targets egui 0.33.3 and cannot directly use our 0.37 context. |
| Why does an idle view keep waking? | [egui repaint causes and inspection UI](https://github.com/emilk/egui/blob/0.37.0/crates/egui/src/context.rs) | Follow the top request to its condition. For a deeper local investigation, `Context::inspection_ui` exposes causes, pass counts and paint stats. Opening an inspector itself changes the workload. |
| Are frames reaching the screen regularly? | [PresentMon](https://github.com/GameTechDev/PresentMon) on Windows | Filter to reviewable.exe. Compare displayed intervals and CPU/GPU durations during continuous motion. Use [eframe's previous-frame CPU time](https://github.com/emilk/egui/blob/0.37.0/crates/eframe/src/epi.rs) as a possible wider CPU measurement including rendering and excluding vsync wait. |
| Is there redundant drawing? | [RenderDoc](https://github.com/baldurk/renderdoc) on supported Windows/Linux backends | Capture one frame. Inspect draws, scissor rectangles and pixel history where supported. egui batches shapes, so draw calls do not map one-to-one to widgets. |

The project’s dev shell includes Samply. Run `direnv reload` if you already use direnv, or enter a fresh `devenv shell`. Outside devenv, install it with `cargo install samply --locked`.

```sh
samply --version
CARGO_PROFILE_RELEASE_DEBUG=1 cargo build --release --locked --bin reviewable
samply record ./target/release/reviewable /path/to/checkout
```

Use a synthetic checkout when sharing captures. Profiles may contain local paths, symbols, command lines or source. On managed Linux machines where perf events are restricted, use the built-in measurements or record on an approved development machine.

## Looking for unnecessary work

An immediate-mode UI rebuilds visible widgets on an active pass. A sidebar being called on every scroll is expected. Investigate sustained wakeups after interaction stops, repeated expensive preparation with unchanged inputs, and painting offscreen content separately.

- In [the app](../src/ui/app/mod.rs), check the conditions around active jumps, queued commands, dragging and progress timers. In [the minimap](../src/ui/minimap/controller.rs), distinguish worker notifications from a continuous repaint loop. egui can issue an additional settling frame after an immediate request.
- [Document painting](../src/ui/text_view/document.rs) already selects visible strips. If center time grows with document length at a fixed viewport, profile preparation and invalidation before adding another cache. Compare the same visible lines in short and long files.
- If switching files feels slow while UI times stay low, use [file-switch diagnostics](file-switch.md) for queue, Git, diff, syntax, first text and first color. `layout-paint` there covers pending file switches only. Keep overlapping stages separate.
