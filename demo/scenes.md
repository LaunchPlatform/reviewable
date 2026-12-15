# Reviewable demo

This is the source of truth for the demo video and the stills. The producer reads each timeline fence. It refuses to record when `timeline.json` does not match those fences. Edit a fence, then run `uv run python -m reviewable_demo --write-timeline` before a video run.

The window is 1920 by 1080, undecorated, at the origin. Click targets in the fences were measured on that window after Syntax only closes the trust banner. The example is a Rust egui file row, the same shape as Reviewable's own row widget: a galley measured into a `rect`, a `response` from `ui.interact`, and a hint chip whose closure rebinds `ui` and `title`. The diff opens on `CentralPanel`, `ui.heading`, `ui.label`, and `ui.button`. The explain column starts at x = 1560.

Reviewable is a desktop app. There is no page to open. The producer starts the `reviewable` binary on the example repo it builds under `demo/work/repo`.

The structural Explain panel is in the product. Call path fills it from the Tree-sitter index. It does not call a language model. Ask question, Prompt, Comment, Wait what, and Custom skill are composer modes under a line selection. The field stores a note on this machine. It does not call a language model. This video does not open the composer. The last scene is a card the producer draws. It is not a control in the app.

The example calls are plain function names in one file: `show` calls `header` and `body`, and `body` calls `row` from two sites. `header` also calls `row`, so `show` and `header` both reach `row`. Syntax only keeps the textual index, and that index draws this path. The video does not start rust-analyzer.

`docs/navigation.md` still says the keyboard design is not implemented. The window implements Zen, the nav map, and the H J K L keys. The scenes follow the window.

The video is silent. Music is added later.

After each click or key, the result stays on screen for about two seconds before the next action. That pause is for reading the title and seeing what changed. A ring expands from every mouse click so the click itself is visible. Scroll-wheel steps do not draw a ring.

```timeline
fps: 30
width: 1920
height: 1080
key_hold_s: 0.7
```

## Scene intro

The viewer sees the diff already open. Syntax only was chosen before the recording, so the trust banner is gone and the textual index is what call path uses. The window does not move. A dim sits over the UI, and the title is centered in a large face.

The name is a very large face in the center, fully drawn on the first frame. The tag line under it is smaller, and it says code review. The title holds, then fades out into the first feature. The whole intro is two seconds. No keys are pressed.

Caption: Reviewable. Makes code review so enjoyable, you'll beg for more.

```timeline
id: intro
duration_s: 2.0
feature: intro
screenshot: 00-intro.png
still_at: 1.0
caption: Reviewable\nMakes code review so enjoyable, you'll beg for more
intro: true
```

## Scene call-path

The viewer sees the pointer on the function name `row` in `fn row`. The hover toolbar shows the button Call path to here. The producer clicks that button.

Explain then shows the heading How code reaches row, with a box diagram. `show` calls `header` and `body`. `body` calls `row` from two sites. `header` calls `row` as well, so both `show` and `header` reach `row`.

The feature is call path to here. No keys are pressed. The click target for the name is the center of `row` on that function. The button sits just above that name. The diagram stays up for about a second after the click.

Caption: Lost in how the code got here? Call path to here walks you back.

```timeline
id: call-path
duration_s: 3.4
feature: call-path
screenshot: 02-call-path.png
still_at: 2.6
name: Call path to here
caption: Lost in how the code got here? This walks you back.
move: 0.4 412 580
click: 1.1 461 553
```

## Scene call-sites

The viewer sees the pointer move onto the edge under `body` in the call diagram, in the explain column on the right. The edge brightens, and so does every path that uses it. The producer clicks the edge. Reviewable jumps to `row(ui, "Files", hint)` inside `body`. The arrow on the `show → body → row` path then jumps to the other site, `row(ui, "Diff", hint)`.

The pointer then moves to the arrow on a path row. That arrow continues the same call-site cycle. The producer clicks it. Each landing stays highlighted for about two seconds before the next move.

The feature is finding the call sites. No keys are pressed. The edge and the arrow coordinates sit in the explain column, which starts at x = 1560.

Caption: Want the exact line that called this? Click the path and land on that call.

```timeline
id: call-sites
duration_s: 6.0
feature: call-sites
screenshot: 03-call-sites.png
still_at: 5.4
name: Jump to the call
caption: Want the exact line that called this? Click the path and land on it.
move: 0.4 1662 284
click: 1.0 1662 284
move: 3.0 1755 344
click: 3.6 1755 344
```

## Scene jump-history

The call-site jumps are already in this tab, all inside `src/main.rs`. The producer clicks `src/summary.rs` in the changed-files list. The editor leaves `main.rs` and opens that file.

Back and Forward sit at the left of the tab strip. Each is a step arrow with a menu beside it. Back returns to `src/main.rs`. Forward returns to `src/summary.rs`. The producer then opens the Back menu. The rows name the file, and it clicks `row · src/main.rs:26 diff`, so the view jumps from `summary.rs` to `fn row`. The pointer then clicks `row` on the path row, which keeps that definition selected. The menu still is taken while the list is open. The scene still is taken after that click, back on `fn row`, which is where the later hovers land.

The feature is back, forward, and the jump list across files. No keys are pressed.

Caption: Left the file? Step back, step forward, or pick the file.

```timeline
id: jump-history
duration_s: 10.4
feature: jump-history
screenshot: 05-jump-history.png
still_at: 10.0
name: Back and forward
caption: Left the file? Step back, step forward, or pick the file.
move: 0.25 110 631
click: 0.60 110 631
move: 2.50 298 38
click: 2.90 298 38
move: 4.70 351 38
click: 5.10 351 38
move: 6.70 321 38
click: 7.10 321 38
extra: 05-history-menu.png 7.60
move: 7.90 420 111
click: 8.30 420 111
move: 8.80 1808 321
click: 9.15 1808 321
```

## Scene zen-nav

The viewer sees the Zen button in the top bar. The producer presses Alt+Z, which is the shortcut printed on that button. The button reads Zen with a dot, and the floating nav map appears at the bottom center. The map is the product's own key hints. The producer also draws the pressed key in the corner so the chord stays readable.

The map starts at the File level. J moves to the next changed file. K moves back. L drills into the current hunk. Each key is followed by a pause so the map or the view can be seen before the next key. The overlay shows Alt+Z, then J, then K, then L. The still is this keyboard view, before fullscreen.

H steps out to the parent level. This scene does not press H.

The feature is Zen mode with vim-like keys.

Caption: Navigate through code changes like a piece of cake, without touching the mouse.

```timeline
id: zen-nav
duration_s: 6.6
feature: zen-nav
screenshot: 04-zen-nav.png
still_at: 5.8
name: Zen mode
caption: Navigate through code changes like a piece of cake, without touching the mouse.
key: 0.3 Alt+Z
key: 1.8 J
key: 3.3 K
key: 4.8 L
```

## Scene zen-fullscreen

F turns on Zen Fullscreen. The top bar and the sidebars hide, and the code fills the window. Tab switches that fullscreen view to Split, so both panes are on screen. Those panes stay for about two seconds. Shift+Tab then returns to Unified, and a second F leaves fullscreen. Later clicks still match the windowed unified layout. The still is the fullscreen split.

The feature is Zen fullscreen.

Caption: Attention is all you need, and code is where you put it.

```timeline
id: zen-fullscreen
duration_s: 6.6
feature: zen-fullscreen
screenshot: 04-zen-fullscreen.png
still_at: 2.8
name: Zen fullscreen
caption: Attention is all you need, and code is where you put it.
key: 0.2 F
key: 1.6 Tab
key: 3.8 Shift+Tab
key: 5.2 F
```

## Scene variable-hover

The viewer sees the pointer on the parameter `title` in `fn row`. That binding is the label, the button, the galley, and the interact id. Those uses light up. `header` binds a different `title` for the heading. The hint chip binds another `title` inside `|ui|`, and that closure's `ui` is not the row parameter, so neither name lights up with the parameter. The parameter does not offer Call path. The References button sits above the name. The next scene clicks it.

The feature is variable highlight on hover. No keys are pressed. The still is this hover.

Caption: Same name, different bindings. Hover one, and only its uses light up.

```timeline
id: variable-hover
duration_s: 3.2
feature: variable-highlight
screenshot: 06-variable-hover.png
still_at: 2.2
name: Highlight a variable
caption: Same name, different bindings. Only this one lights up.
move: 0.4 602 580
```

## Scene references

The pointer is already on the parameter `title`. The producer clicks References on the toolbar above that name. Explain replaces the call diagram with the uses of that binding. The column is too narrow to read those lines, so the producer drags its left edge left until each use is a full line. The list is `src/main.rs` only. `header`'s `title` and the closure's `title` are other bindings, so they are not rows. The producer clicks the `ui.label(title)` row. The editor jumps to that use and selects the name. The list stays open. The edge is dragged back before the color scene, so later clicks keep their places. The next scene pins a color on that same binding.

The feature is the references list. No keys are pressed. The still is the widened list after the jump.

Caption: Every use of this name, in one list. Click a row and land on it.

```timeline
id: references
duration_s: 8.8
feature: references
screenshot: 06-references.png
still_at: 5.8
name: References
caption: Every use of this name, in one list. Click a row and land on it.
move: 0.2 630 552
click: 0.5 630 552
drag: 1.2 1560 480 980 480
extra: 06-references-list.png 3.2
move: 4.0 1200 197
click: 4.4 1200 197
drag: 6.8 980 480 1560 480
```

## Scene color-labels

The viewer sees a right-click on that same `title`. The menu says Keep highlight and shows nine color boxes. The producer clicks teal. The uses of that binding keep a teal wash after the pointer leaves.

The pointer then right-clicks `hint` on the same line. The producer clicks violet. `title` stays teal and `hint` is violet. The pointer then leaves the menu, and the wash sits so the two colors can be told apart.

The code then scrolls down and back up, about one second each way, with a short pause at the bottom. The colored names travel with the text and are still colored when the view returns. The menu still is taken while the first menu is open. The scene still is taken after the scroll returns, with the menu closed.

The feature is color labeling. The product calls the control Keep highlight. No keys are pressed.

Caption: Pin a color on the name you care about. It stays with that symbol while you scroll.

```timeline
id: color-labels
duration_s: 7.0
feature: color-labels
screenshot: 07-color-labels.png
still_at: 6.8
name: Pin a color
caption: It stays on that symbol while you scroll.
right_click: 0.3 602 580
extra: 07-keep-highlight-menu.png 0.8
click: 1.2 716 715
right_click: 2.6 700 580
click: 3.2 834 715
move: 3.6 320 460
scroll: 4.4 down 700 420
scroll: 4.7 down 700 420
scroll: 5.0 down 700 420
scroll: 5.3 down 700 420
scroll: 5.8 up 700 420
scroll: 6.1 up 700 420
scroll: 6.4 up 700 420
scroll: 6.7 up 700 420
```

## Scene minimap

The code mini-map is the rail on the right edge of the code. Each hunk is a colored mark on that rail, at least a few pixels tall, and a click on a mark jumps the view to that hunk. The producer waits until the marks are readable, then clicks the lower mark. The view moves to the changed names in `notes`, the second `for title` loop. One click is the whole interaction.

The feature is the mini-map jump. No keys are pressed. After the click, the jumped view stays put for about two seconds. The still is taken after the view has moved.

Caption: A long file, and the change is a small mark. The minimap jumps you there.

```timeline
id: minimap
duration_s: 3.4
feature: minimap
screenshot: 09-minimap.png
still_at: 2.8
name: Minimap
caption: A long file. The change is a small mark. Jump straight to it.
move: 0.8 1512 401
click: 1.4 1512 401
```

## Scene coming-soon

The viewer sees a full-frame card. The lines are "Explain code, coming soon." and "Deeper AI help is on the way." The producer draws this card over the recording. Reviewable does not have an explain-code action that calls a model, and this scene does not pretend to click one.

The feature is the upcoming LLM work, marked as coming soon. The still is this card. The video has no soundtrack.

Caption: Explain code, coming soon. Deeper AI help is on the way.

```timeline
id: coming-soon
duration_s: 2.2
feature: coming-soon
screenshot: 08-coming-soon.png
still_at: 1.0
name: Explain code, coming soon
caption: Deeper AI help is on the way.
card: true
```
