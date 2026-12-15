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
- `screenshots/05-history-menu.png`
- `screenshots/06-variable-hover.png`
- `screenshots/06-references.png`
- `screenshots/06-references-list.png`
- `screenshots/07-color-labels.png`
- `screenshots/07-keep-highlight-menu.png`
- `screenshots/08-coming-soon.png`

Stills are frames of the finished video, so a scene that shows keys includes the keystroke overlay. The coming-soon card is `08-coming-soon.png`.

Check the script and the timeline without a display:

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
| intro | 2.0 | Large title on the first frame, then it fades out |
| call-path | 3.4 | Call path to here |
| call-sites | 6.0 | Click an edge, then the path arrow, to cycle call sites |
| jump-history | 10.4 | Open summary.rs, then Back, Forward, and a main.rs stop in the menu |
| zen-nav | 6.6 | Zen mode and vim keys, without the mouse |
| zen-fullscreen | 6.6 | Fullscreen, then split, held before it returns |
| variable-hover | 3.2 | Hover highlight for one symbol |
| references | 8.8 | References list, widened so each use is a full line, then a click that jumps to one use |
| color-labels | 7.0 | Keep highlight, a hold on the two colors, then scroll down and back |
| minimap | 3.4 | Click a mini-map hunk mark to jump the view |
| coming-soon | 2.2 | Explain code, coming soon |

The total is 59.6 seconds. The hard cap in the producer is 60 seconds. The intro is two seconds, on the first frame, over the still UI, and fades out into the first feature. The product name is a very large face in the center. The smaller tag line is "Makes code review so enjoyable, you'll beg for more." Syntax only is chosen before the recording, so the video does not show that click. On each feature the name is large and the marketing line under it is smaller. After each click or key, the result stays on screen before the next action. Call path is followed by the call-site jumps, all inside `src/main.rs`. The next click opens `src/summary.rs`. Back returns to `src/main.rs`, Forward returns to `src/summary.rs`, and the Back menu picks `fn row` in `src/main.rs` from the list. Zen mode says you can move through the changes without the mouse. Zen fullscreen then says attention stays on the code. F fills the screen, Tab opens the split panes and they stay for about two seconds, Shift+Tab returns to one pane, then F returns to the windowed layout. The hover on `title` lights only that binding. References then lists those uses. The explain column is dragged wider so each use is a full line, and a row click lands on `ui.label(title)`. The column is dragged back before the color scene. A pressed key stays on screen for 0.7 seconds. Every mouse click draws an expanding ring at the pointer. The color scene holds the two washes, then scrolls about one second down and one second back.

Ask question, Prompt, Comment, Wait what, and Custom skill are composer modes. The field stores a note on this machine. It does not call a language model. The video does not open the composer. The Explain panel that call path fills is Tree-sitter structure.

## Soundtrack

The video is silent. Music will be added later. The producer does not mix a soundtrack, and this directory ships no audio file.

## Residual variance

Pixel-identical output across machines is not required. Font hinting, egui animation frames, symbol-index timing, and the X11 grab can differ by a frame. The grab encodes with libx264 ultrafast so the capture stays on the action clock instead of falling behind it. The scene order, durations, keystrokes, click targets, and ffmpeg graph come from the scene file. There is no random sleep in the timeline. The producer waits for the X socket and the Reviewable window before the grab. It then drops every grab frame from before the action clock, so the finished file does not open on a frozen startup frame.

## Example

`example/base` is the `main` commit. `example/review` is the `review` branch. The sample is a small egui file row, not part of the Reviewable Cargo workspace, and the producer does not compile it. `row` measures a galley, allocates a `rect`, and paints from the `response`, which is the same shape as the file rows in the app. A hint chip is a `|ui|` closure, so that `ui` and the chip's `title` are different bindings from the row parameters. `show` calls `header` and `body`. `body` calls `row` from two sites, and `header` calls `row` as well. The lines on screen are `CentralPanel`, `ui.heading`, `ui.label`, and `ui.button`. `notes` paints a second list below that, so the code can scroll and the mini-map has a hunk to click. It does not call `row`. `src/summary.rs` is a second changed file so J and K have somewhere to move. `src/theme.rs` is unchanged. The files are pinned in this repo. The producer does not clone anything.

## README hero

`docs/readme-hero.png` is not a scene still. The nav map fades a couple of seconds after the last Zen key, which is before the colors are pinned, so the video never has the call-path diagram, the pinned colors, and the nav map in one frame. After the timeline clock ends, and before the app quits, the producer presses Home. Zen is still on, so Home returns to the top of the file and opens the nav map again. The Explain panel stays open. The producer then grabs that one frame. A re-run of the producer refreshes the file.
