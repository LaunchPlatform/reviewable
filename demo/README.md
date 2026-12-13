# Reviewable demo video

This kit rebuilds the same demo from `scenes.md`. That file is the source of truth for the scenes, the order, the durations, the keystrokes, and the click targets. `timeline.json` is generated from it. The producer exits if the two disagree.

## Regenerate the video and the stills

From this directory:

```bash
uv sync --group dev
REVIEWABLE_BIN=/path/to/reviewable uv run python -m reviewable_demo
```

`REVIEWABLE_BIN` is the Reviewable executable (`cargo run --release -- path` builds it from the repo root, then pass `target/release/reviewable`). Reviewable is a desktop app and has no URL. If `REVIEWABLE_BIN` is unset, the producer stops before it writes a screenshot or a video.

The same command overwrites:

- `output/reviewable-demo.mp4` (gitignored)
- `screenshots/01-open-the-diff.png`
- `screenshots/02-call-path.png`
- `screenshots/03-call-sites.png`
- `screenshots/04-zen-nav.png`
- `screenshots/05-jump-history.png`
- `screenshots/06-variable-hover.png`
- `screenshots/07-color-labels.png`
- `screenshots/07-keep-highlight-menu.png`
- `screenshots/08-coming-soon.png`

Stills are frames of the finished video, so a scene that shows keys includes the keystroke overlay. The coming-soon card is `08-coming-soon.png`.

Check the script, the timeline, and the music license without a display:

```bash
uv run python -m reviewable_demo --check
```

After you edit a timeline fence in `scenes.md`:

```bash
uv run python -m reviewable_demo --write-timeline
```

Tests that do not need the app:

```bash
uv run pytest
```

## What must already be available

You do not start the app yourself. The producer builds a git repo from `example/` at `work/repo`, with fixed author, dates, and messages, and launches the binary on it. It sets `XDG_DATA_HOME` to `work/xdg` so the trust banner appears on every run and your own Reviewable data stays put. It sets `REVIEWABLE_VIEWPORT=1920x1080`, which opens an undecorated window at that size.

Leave `DISPLAY` unset to use Xvfb at 1920 by 1080. If `DISPLAY` is already set, that screen needs to be at least 1920 by 1080, because the grab is that size. `ffmpeg`, `xdotool`, and `git` must be on `PATH`. The overlay font is Noto Sans when it is installed, otherwise DejaVu Sans. Set `REVIEWABLE_DEMO_FONT` to force a `.ttf`. A different font changes the overlay glyphs only. A machine with no GPU needs a Vulkan software driver. Point `VK_DRIVER_FILES` at lavapipe (`lvp_icd.json`) before the command above. Before each key, the producer parks the pointer on the sidebar. An open tooltip is a popup, and a popup swallows Zen and history keys.

## What each scene shows

| Scene | Seconds | Feature |
| --- | ---: | --- |
| open-the-diff | 3.0 | Open the local diff and choose Names only |
| call-path | 3.5 | Call path to here |
| call-sites | 4.5 | Click an edge, then the path arrow, to cycle call sites |
| zen-nav | 4.0 | Zen mode, the nav map, and Alt+Z, J, K, L |
| jump-history | 2.5 | Alt+Left and Alt+Right |
| variable-hover | 2.5 | Hover highlight for one symbol |
| color-labels | 5.0 | Keep highlight color boxes |
| coming-soon | 3.5 | Explain code and deeper LLM help, coming soon |

The total is 28.5 seconds. The hard cap in the producer is 60 seconds. A pressed key stays on screen for 0.45 seconds, which is long enough to read the chord and short enough that the next key does not stack on it.

Ask AI, Wait what, and Custom skill are Zen selection labels. They only queue a notice that LLM skills are not wired. The video does not select them. The Explain panel that call path fills is Tree-sitter structure.

## Music

Uptempo atmospheric electronic tune by obscure music. Source: https://opengameart.org/content/uptempo-atmospheric-electronic-tune. The page lists the license as CC0 and says the piece is released under public domain. The file is `music/uptempo-atmospheric.mp3`, the unmodified recording from that page. `music/LICENSE` has the CC0 1.0 text and the SHA256. Attribution is not required, so the end card has no music credit. Playback starts at 8 seconds on every run, after the opening fade, looped under the captions at volume 0.2.

## Residual variance

Pixel-identical output across machines is not required. Font hinting, egui animation frames, symbol-index timing, and the X11 grab can differ by a frame. The grab encodes with libx264 ultrafast so the capture stays on the action clock instead of falling behind it. The scene order, durations, keystrokes, click targets, music offset, and ffmpeg graph come from the scene file. There is no random sleep in the timeline. The producer waits for the X socket and the Reviewable window before the grab. It then drops every grab frame from before the action clock, so the finished file does not open on a frozen startup frame.

## Example

`example/base` is the `main` commit. `example/review` is the `review` branch. `price_order` calls `tax_for` twice. `place_order` and `preview_invoice` call `price_order`. `tax.py` is a second changed file so J and K have somewhere to move. The files are pinned in this repo. The producer does not clone anything.
