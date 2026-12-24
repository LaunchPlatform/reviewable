# How much of resize layout can we reuse?

This is an offline Rust experiment using egui 0.37.0. It explores the prepare-once approach popularized by [Pretext](https://github.com/chenglou/pretext). The desktop app keeps its existing renderer. The only connection to the app is a test module in the Markdown viewer.

## Reproduce

Run from the repository root with the pinned Rust toolchain. Use an idle machine and compare wall times within a run. The standalone crate has its own lockfile and no window or GPU requirement.

```sh
cargo test --manifest-path experiments/resize/Cargo.toml --release --locked
cargo run --manifest-path experiments/resize/Cargo.toml --release --locked
cargo test --locked --lib compare_preview_resize -- --ignored --nocapture
```

The third command exercises the real Markdown widget in the default test profile. Add `--release` to that command for an optimized app build. Compare the two paths inside that test separately from the standalone results.

## What is measured

### Selectable prose

[The preview](src/preview.rs) draws the same immutable text jobs inside an egui scroll area in three modes.

* **Current** models how the Markdown file preview invalidates all block measurements after a width change. At steady width it skips previously measured offscreen blocks. This uses native labels and prebuilt text jobs, omitting Markdown parsing and span construction. Chat already has a cheaper approximate path during some splitter drags.
* **Prepared** shapes each paragraph once in an independent font store. [The line breaker](src/prose.rs) retains each glyph's horizontal bounds and three bit masks per 64 glyphs for word, dash and punctuation breaks. It searches for overflow, then chooses the last eligible break in priority order. It falls back to a linear scan when glyph ends are unordered. The visible labels still use egui's own rendering and selection.
* **Reuse** also indexes cumulative block heights and skips entire ranges above and below the viewport. If every break still matches and the label isn't width-clamped, it asks egui for the previous width's cached layout. It keeps the original label IDs and does not keep texture coordinates across frames.

Each mode gets a separate context and the first mode rotates on each resize frame. The harness records the first frame separately, warms the initial width and measures 41 increases of three points in a 540-point-high window, followed by 20 fixed-width frames. The timer covers `Context::run_ui` through shape generation. Verification, final mesh tessellation, GPU presentation and the rest of the desktop UI are excluded. Preparation is reported separately. Measurement bytes include glyph bounds, masks and paragraph metadata. They exclude the input, temporary font store, UI caches, position index and scratch buffers.

The release harness checks document height, visible text, label positions, line lengths and four hit tests per visible row against the baseline. Separate tests cover changes in both directions, scrolling, copying text selected before a resize, and exact row endings at 115 widths across four scales. [The widget test](widget.rs) feeds estimated extents into the actual preview cache for 128 plain Markdown paragraphs over 21 widths and scroll positions. It checks that offscreen layouts were skipped, and compares height, visible labels, positions and row counts.

### Source and split panes

[The source experiment](src/source.rs) compares snapshots of the scalar wrap counter on master at `c765641` and the ASCII shortcut from [PR #295](https://github.com/LaunchPlatform/reviewable/pull/295). It encodes runs of one-, two- and four-cell characters, sharing identical patterns across lines. Reflow packs each pattern once per pane, then writes every row height, including the taller of two panes and the app's extra space under wrapped text.

One warm-up and 60 measured widths rotate the order of the three implementations. The benchmark compares all 20,298,848 row heights including warm-up. Source samples repeat lines from the viewer, with a second set adding tabs, CJK, emoji and line numbers. The distinct-pattern case tests the cost of poor sharing. Memory includes IDs, retained runs and count storage, excluding the temporary interning map and output. These timings exclude strip construction, note placement, syntax styling and paint.

## Boundaries for integration

* The prose fixture uses default egui fonts, fixed 20-point lines and one left-aligned paragraph per job. Use native layout for mixed line heights, links that create multiple widgets, indentation, images, headings, tables, hard breaks and elision until those cases have their own checks. Default fonts may display missing glyphs. Matching egui's line breaks does not establish correct language shaping.
* Treat prepared data as immutable per document, font stack, style, zoom and scale. Rebuild it on any such change. Only the available width and scroll position vary within a preview. The experiment prepares synchronously outside the frame timer. Production would need a cancellable worker, generation checks and a memory budget. Keep showing the current renderer until valid data arrives.
* One giant visible paragraph still needs native layout whenever a break changes. For small documents the setup cost can outweigh the entire saving. A practical rollout should start with large, stable text previews, and measure whole-window frame times under real drag input.
* The source model preserves Reviewable's own cell rules. It does not address comment lookup costs or the difference between those cell rules and font shaping.

The character classes and break priorities follow epaint 0.37.0. See [the upstream MIT license](LICENSE-epaint).
