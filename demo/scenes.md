# Reviewable demo

This is the source of truth for the demo video and the stills. The producer reads each timeline fence. It refuses to record when `timeline.json` does not match those fences. Edit a fence, then run `uv run python -m reviewable_demo --write-timeline` before a video run.

The window is 1920 by 1080, undecorated, at the origin. Click targets in the fences were measured on that window after Names only closes the trust banner. The example is a small Rust egui app. The diff opens on `CentralPanel`, `ui.heading`, `ui.label`, and `ui.button`. The explain column starts at x = 1560.

Reviewable is a desktop app. There is no page to open. The producer starts the `reviewable` binary on the example repo it builds under `demo/work/repo`.

The structural Explain panel is in the product. Call path fills it from the Tree-sitter index. It does not call a language model. Ask AI, Wait what, and Custom skill are labels on the Zen selection node. Choosing one only posts a notice that LLM skills are not wired. This video does not select them. The last scene is a card the producer draws. It is not a control in the app.

The example calls are plain function names in one file: `show` calls `header` and `body`, and `body` calls `row` from two sites. `header` also calls `row`, so `show` and `header` both reach `row`. Names only keeps the textual index, and that index draws this path. The video does not start rust-analyzer.

`docs/navigation.md` still says the keyboard design is not implemented. The window implements Zen, the nav map, and the H J K L keys. The scenes follow the window.

The video is silent. Music is added later.

```timeline
fps: 30
width: 1920
height: 1080
key_hold_s: 0.5
```

## Scene open-the-diff

The viewer sees Reviewable open on the example, with the trust banner across the top. The producer clicks Names only at once. That choice keeps the textual name index, which is what call path uses for this sample.

After the banner closes, the review branch is checked out against main. The diff of `src/main.rs` is in the center. `src/summary.rs` is the other changed file. `src/theme.rs` is unchanged, so it stays off the changed-file list.

The feature is opening a local diff. No keys are pressed. The scene ends once the diff is on screen.

Caption: Open a local repository. The review branch diff is already on screen.

```timeline
id: open-the-diff
duration_s: 1.0
feature: open-diff
screenshot: 01-open-the-diff.png
still_at: 0.65
caption: Open a local repository. The review branch diff is already on screen.
click: 0.1 1101 55
```

## Scene call-path

The viewer sees the pointer on the function name `row` in `fn row`. The hover toolbar shows the button Call path to here. The producer clicks that button.

Explain then shows the heading How code reaches row, with a box diagram. `show` calls `header` and `body`. `body` calls `row` from two sites. `header` calls `row` as well, so both `show` and `header` reach `row`.

The feature is call path to here. No keys are pressed. The click target for the name is the center of `row` on that function. The button sits just above that name.

Caption: Call path to here draws every caller of this function.

```timeline
id: call-path
duration_s: 2.0
feature: call-path
screenshot: 02-call-path.png
still_at: 1.4
caption: Call path to here draws every caller of this function.
move: 0.2 412 580
click: 0.7 461 553
```

## Scene call-sites

The viewer sees the pointer move onto the edge under `body` in the call diagram, in the explain column on the right. The edge brightens, and so does every path that uses it. The producer clicks the edge. Reviewable jumps to `row(ui, "Files", hint)` inside `body`. The arrow on the `show → body → row` path then jumps to the other site, `row(ui, "Diff", hint)`.

The pointer then moves to the arrow on a path row. That arrow continues the same call-site cycle. The producer clicks it. The scene ends about 0.8 seconds after that highlight lands.

The feature is finding the call sites. No keys are pressed. The edge and the arrow coordinates sit in the explain column, which starts at x = 1560.

Caption: Click an edge to land on the next call site.

```timeline
id: call-sites
duration_s: 3.0
feature: call-sites
screenshot: 03-call-sites.png
still_at: 2.6
caption: Click an edge to land on the next call site.
move: 0.2 1662 284
click: 0.6 1662 284
move: 1.45 1755 344
click: 2.2 1755 344
```

## Scene zen-nav

The viewer sees the Zen button in the top bar. The producer presses Alt+Z, which is the shortcut printed on that button. The button reads Zen with a dot, and the floating nav map appears at the bottom center. The map is the product's own key hints. The producer also draws the pressed key in the corner so the chord stays readable.

The map starts at the File level. J moves to the next changed file. K moves back. L drills into the current hunk. Each key is followed by about one second so the map or the view can be seen. The overlay shows Alt+Z, then J, then K, then L. The still is taken while L is on screen, with the map still up.

H steps out to the parent level, and Tab switches the view. The map labels those keys. This scene does not press them.

The features are Zen mode, the nav map, and vim-like keys.

Caption: Zen mode shows the nav map. J, K, and L move like vim.

```timeline
id: zen-nav
duration_s: 4.0
feature: zen-nav
screenshot: 04-zen-nav.png
still_at: 3.4
caption: Zen mode shows the nav map. J, K, and L move like vim.
key: 0.2 Alt+Z
key: 1.15 J
key: 2.1 K
key: 3.05 L
```

## Scene jump-history

Each tab has Back and Forward. Each is a button with a small menu. The mouse back button does the same step. The producer presses Alt+Left, then Alt+Right, which are the shortcuts in the window. About one second passes after each chord so the view can move. The overlay shows those chords. The view steps back one jump, then forward again.

Call path to here already recorded the function in this tab's history, so there is a jump to return to.

The feature is next and previous jump points.

Caption: Alt+Left and Alt+Right walk this tab's jump history.

```timeline
id: jump-history
duration_s: 2.0
feature: jump-history
screenshot: 05-jump-history.png
still_at: 1.5
caption: Alt+Left and Alt+Right walk this tab's jump history.
key: 0.2 Alt+Left
key: 1.15 Alt+Right
```

## Scene variable-hover

The viewer sees the pointer on the parameter `title` in `fn row`. That binding is also used in `ui.label(title)` and `ui.button(title)`. Those uses light up. A different `title` in `header` is another binding, so it stays dark. The parameter does not open the call-path toolbar.

The feature is variable highlight on hover. No keys are pressed. The still is this hover.

Caption: Hover a name. Every use of that symbol lights up.

```timeline
id: variable-hover
duration_s: 1.5
feature: variable-highlight
screenshot: 06-variable-hover.png
still_at: 0.8
caption: Hover a name. Every use of that symbol lights up.
move: 0.2 602 580
```

## Scene color-labels

The viewer sees a right-click on that same `title`. The menu says Keep highlight and shows nine color boxes. The producer clicks teal. The uses of that binding keep a teal wash after the pointer leaves.

The pointer then right-clicks `hint` on the same line. The producer clicks violet. `title` stays teal and `hint` is violet. The pointer then leaves the menu, and the wash sits on screen long enough to read which symbol has which color.

The code then scrolls down and back up, about one second each way. The colored names travel with the text and are still colored when the view returns. The menu still is taken while the first menu is open. The scene still is taken after the scroll returns, with the menu closed.

The feature is color labeling. The product calls the control Keep highlight. No keys are pressed.

Caption: Keep highlight pins a color on that symbol.

```timeline
id: color-labels
duration_s: 7.5
feature: color-labels
screenshot: 07-color-labels.png
still_at: 7.2
caption: Keep highlight pins a color on that symbol.
right_click: 0.2 602 580
extra: 07-keep-highlight-menu.png 0.7
click: 1.0 716 691
right_click: 1.85 700 580
click: 2.6 834 691
move: 2.9 320 460
scroll: 4.6 down 700 420
scroll: 4.9 down 700 420
scroll: 5.2 down 700 420
scroll: 5.5 down 700 420
scroll: 5.7 up 700 420
scroll: 6.0 up 700 420
scroll: 6.3 up 700 420
scroll: 6.6 up 700 420
```

## Scene minimap

The code mini-map is the rail on the right edge of the code. Each hunk is a colored mark on that rail, at least a few pixels tall, and a click on a mark jumps the view to that hunk. The producer waits until the marks are readable, then clicks the lower mark. The view moves to the changed lines at the bottom of `notes`. One click is the whole interaction.

The feature is the mini-map jump. No keys are pressed. The still is taken after the view has moved.

Caption: Click a mini-map mark to jump to that hunk.

```timeline
id: minimap
duration_s: 4.0
feature: minimap
screenshot: 09-minimap.png
still_at: 2.8
caption: Click a mini-map mark to jump to that hunk.
move: 1.0 1512 357
click: 1.4 1512 357
```

## Scene coming-soon

The viewer sees a full-frame card. The sentence is "Explain code and deeper LLM help, coming soon." The producer draws this card over the recording. Reviewable does not have an explain-code action that calls a model, and this scene does not pretend to click one.

The feature is the upcoming LLM work, marked as coming soon. The still is this card. The video has no soundtrack.

Caption: Explain code and deeper LLM help, coming soon.

```timeline
id: coming-soon
duration_s: 3.5
feature: coming-soon
screenshot: 08-coming-soon.png
still_at: 1.2
caption: Explain code and deeper LLM help, coming soon.
card: true
```
