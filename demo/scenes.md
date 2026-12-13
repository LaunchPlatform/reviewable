# Reviewable demo

This is the source of truth for the demo video and the stills. The producer reads each timeline fence. It refuses to record when `timeline.json` does not match those fences. Edit a fence, then run `uv run python -m reviewable_demo --write-timeline` before a video run.

The window is 1920 by 1080, undecorated, at the origin. Click targets in the fences were measured on that window. Names only sits on the trust banner. After that click the banner closes and the first code row moves up, so later targets use the post-banner layout. `tax_for` is then near y = 131, and the explain column starts at x = 1560.

Reviewable is a desktop app. There is no page to open. The producer starts the `reviewable` binary on the example repo it builds under `demo/work/repo`.

The structural Explain panel is in the product. Call path fills it from the Tree-sitter index. It does not call a language model. Ask AI, Wait what, and Custom skill are labels on the Zen selection node. Choosing one only posts a notice that LLM skills are not wired. This video does not select them. The last scene is a card the producer draws. It is not a control in the app.

`docs/navigation.md` still says the keyboard design is not implemented. The window implements Zen, the nav map, and the H J K L keys. The scenes follow the window.

```timeline
fps: 30
width: 1920
height: 1080
music_offset_s: 8
music_volume: 0.2
key_hold_s: 0.45
```

## Scene open-the-diff

The viewer sees Reviewable open on the example, with the trust banner across the top. The producer clicks Names only. That choice keeps the textual name index, which is what call path uses. Trust project would start rust-analyzer, and this sample is Python.

After the banner closes, the review branch is checked out against main. The diff of `src/billing/checkout.py` is in the center. `tax.py` is the other changed file. `receipt.py` is unchanged, so it stays off the changed-file list.

The feature is opening a local diff. No keys are pressed.

Caption: Open a local repository. The review branch diff is already on screen.

```timeline
id: open-the-diff
duration_s: 3.0
feature: open-diff
screenshot: 01-open-the-diff.png
still_at: 1.6
caption: Open a local repository. The review branch diff is already on screen.
click: 0.4 1102 52
```

## Scene call-path

The viewer sees the pointer on the function name `tax_for` at the top of `checkout.py`. The hover toolbar shows the button Call path to here. The producer clicks that button.

Explain then shows the heading How code reaches tax_for, with a box diagram. `price_order` calls `tax_for` twice. `place_order` and `preview_invoice` call `price_order`, so those paths reach `tax_for` too.

The feature is call path to here. No keys are pressed. The click target for the name is the center of `tax_for` on line 1. The button sits just above that name.

Caption: Call path to here draws every caller of this function.

```timeline
id: call-path
duration_s: 3.5
feature: call-path
screenshot: 02-call-path.png
still_at: 1.8
caption: Call path to here draws every caller of this function.
move: 0.3 440 131
click: 0.8 470 105
```

## Scene call-sites

The viewer sees the pointer move onto an edge in the call diagram, in the explain column on the right. The edge brightens, and so does every path that uses it. The producer clicks the edge. Reviewable jumps to the next call site of `tax_for` inside `price_order`, then wraps on a later click.

The pointer then moves to the arrow on a path row. That arrow continues the same call-site cycle. The producer clicks it.

The feature is finding the call sites. No keys are pressed. The edge and the arrow coordinates sit in the explain column, which starts at x = 1560.

Caption: Click an edge to land on the next call site.

```timeline
id: call-sites
duration_s: 4.5
feature: call-sites
screenshot: 03-call-sites.png
still_at: 3.2
caption: Click an edge to land on the next call site.
move: 0.3 1740 284
click: 0.7 1740 284
move: 1.7 1834 324
click: 2.2 1834 324
```

## Scene zen-nav

The viewer sees the Zen button in the top bar. The producer presses Alt+Z, which is the shortcut printed on that button. The button reads Zen with a dot, and the floating nav map appears at the bottom center. The map is the product's own key hints. The producer also draws the pressed key in the corner so the chord stays readable.

The map starts at the File level. J moves to the next changed file. K moves back. L drills into the current hunk. The producer presses those three keys in that order. The overlay shows Alt+Z, then J, then K, then L. The still is taken while L is on screen, with the map still up.

H steps out to the parent level, and Tab switches the view. The map labels those keys. This scene does not press them.

The features are Zen mode, the nav map, and vim-like keys.

Caption: Zen mode shows the nav map. J, K, and L move like vim.

```timeline
id: zen-nav
duration_s: 4.0
feature: zen-nav
screenshot: 04-zen-nav.png
still_at: 2.3
caption: Zen mode shows the nav map. J, K, and L move like vim.
key: 0.3 Alt+Z
key: 1.0 J
key: 1.5 K
key: 2.0 L
```

## Scene jump-history

Each tab has Back and Forward. Each is a button with a small menu. The mouse back button does the same step. The producer presses Alt+Left, then Alt+Right, which are the shortcuts in the window. The overlay shows those chords. The view steps back one jump, then forward again.

Call path to here already recorded the function in this tab's history, so there is a jump to return to.

The feature is next and previous jump points.

Caption: Alt+Left and Alt+Right walk this tab's jump history.

```timeline
id: jump-history
duration_s: 2.5
feature: jump-history
screenshot: 05-jump-history.png
still_at: 1.4
caption: Alt+Left and Alt+Right walk this tab's jump history.
key: 0.3 Alt+Left
key: 1.1 Alt+Right
```

## Scene variable-hover

The viewer sees the pointer on the parameter `amount` in `def tax_for(amount, rate)`. That binding is also used on the next line, `taxable = amount`. Both uses light up. A different `amount` in `apply_discount` is another binding, so it stays dark. The parameter does not open the call-path toolbar.

The feature is variable highlight on hover. No keys are pressed. The still is this hover.

Caption: Hover a name. Every use of that symbol lights up.

```timeline
id: variable-hover
duration_s: 2.5
feature: variable-highlight
screenshot: 06-variable-hover.png
still_at: 1.2
caption: Hover a name. Every use of that symbol lights up.
move: 0.3 492 131
```

## Scene color-labels

The viewer sees a right-click on that same `amount`. The menu says Keep highlight and shows nine color boxes. The producer clicks teal. The uses of that binding keep a teal wash after the pointer leaves.

The pointer then right-clicks `rate` on the same line. The producer clicks violet. `amount` stays teal and `rate` is violet. The menu still is taken while the first menu is open. The scene still is taken after both colors are pinned.

The feature is color labeling. The product calls the control Keep highlight. No keys are pressed.

Caption: Keep highlight pins a color on that symbol.

```timeline
id: color-labels
duration_s: 5.0
feature: color-labels
screenshot: 07-color-labels.png
still_at: 3.8
caption: Keep highlight pins a color on that symbol.
right_click: 0.3 492 131
extra: 07-keep-highlight-menu.png 0.8
click: 1.3 607 243
right_click: 2.2 548 131
click: 2.8 682 243
```

## Scene coming-soon

The viewer sees a full-frame card. The sentence is "Explain code and deeper LLM help, coming soon." The producer draws this card over the recording. Reviewable does not have an explain-code action that calls a model, and this scene does not pretend to click one.

The feature is the upcoming LLM work, marked as coming soon. The still is this card. The music is Uptempo atmospheric electronic tune by obscure music, released CC0. Playback starts 8 seconds into that file, after the opening fade. The card does not carry a music credit. The license file next to the audio says attribution is not required.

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
