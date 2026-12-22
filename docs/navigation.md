# Keyboard navigation system

12 December 2026. This is a design note capturing the initial idea for keyboard-first navigation in Reviewable. None of this is implemented yet. See [design.md](design.md) for overall product intent, code addresses, comments, and skills.

## Goals

- Let a reviewer move through a review quickly without leaving the keyboard.
- Use Vim-inspired motion keys (`H`, `J`, `K`, `L`, `V`, etc.) without forcing strict 100% Vim semantics where review workflows want something clearer.
- Make the current location, available moves, and view modes discoverable on screen without permanently consuming layout space.

## Core concepts: levels and views

Navigation is built around two orthogonal axes: **levels** and **views**.

### Levels (horizontal hierarchy: `H` / `L`)

Levels represent nested scopes in a review, from coarse to fine (for example: Project -> PRs / Branches / Commits -> Hunks -> Lines -> Selection).

- `L` (right) drills down into the next level from the currently selected item. From a PR, branch or commit, press `L` to reach the first change. Press `L` again to navigate individual lines.
- `H` (left) steps back out to the parent level.
- `J` (down) and `K` (up) move between sibling items at the current level (for example, moving between changed files, or between hunks).

### Views (same level, different modes: `Tab` / `Shift+Tab`)

A single level can expose multiple **views** (modes) for the same item. `Tab` cycles forward through the views available at the current level without changing depth, and `Shift+Tab` cycles backward (wrapping around at both ends).

At the **Hunk** and **Line** levels, views switch the diff layout and active pane:

1. **Unified** (default): single-column unified diff layout.
2. **Split right** (`Tab`): side-by-side split diff focused on the right pane (after modification / review side). The Zen map labels it `Split right - Review` plus a short id of that commit.
3. **Split left** (`Tab`, or `Shift+Tab` from Unified): side-by-side split diff focused on the left pane (before modification / base side), enabling line navigation and comments on removed/base lines. The Zen map labels it `Split left - Original` plus a short id of that pane's commit (the merge base on a three-dot branch diff, otherwise the base commit). A pane with no commit keeps the plain name.

Once `L` reaches a line, the same cards lead with `Lines`, then the layout: `Lines · Unified`, `Lines · Split left - Original`, or `Lines · Split right - Review`, plus that short id. Tab still switches the layout and stays on the line. After `V` selects lines, Tab cycles the composer modes instead, and the field opens on Ask question.

Every layout supports drilling down from **Hunk** (`L`) -> **Line** (`V` -> `L`) -> **Selection**. Switching between **Unified**, **Split right**, and **Split left** preserves the exact visual row/position (mapping right-side and left-side line numbers across the same split row) and briefly highlights the destination.

At **Hunk** level, one outline frames the whole change across both panes in split view or around the visible change in unified view. Only the border pulses on arrival. At **Line** level, the outline follows the current line in the focused pane.

## Initial level hierarchy

For the first version, the **current Project** is the root of the tree. Switching between different projects inside the same window is deferred for later; the model still allows adding a `Projects` level above the current project if multi-project windows are introduced.

```text
Project (current root)
├── PR(s) / Branches  <--[Tab]-->  Commits  (V to select a commit range)
│   └── Hunks  (J / K across files, Ctrl+F / Ctrl+B between files)
│       └── Lines  (Vim-like line / page motion on the active pane; V to select)
│           └── Lines selected with V (composer opens on Ask question)
│               └── Ask question  <--[Tab]-->  Comment  <--[Tab]-->  Wait what  <--[Tab]-->  Custom skill
```

## Keybindings overview

| Key | Role |
| --- | --- |
| `H` | Move left to the parent level. |
| `L` | Move right into the child level (File -> Hunk -> Line -> Selection). |
| `J` / `K` | Move down / up between siblings at the current level, or extend a selection in visual mode. |
| `gg` / `G` (`Home` / `End`) | Jump to the first / last item in the current list (branches, commits, files, hunks, lines, or selection actions), extending visual range when active. |
| `Ctrl+F` / `Ctrl+B` | At a hunk, jump to the first change in the next / previous file. At a line, page forward / backward with two lines of overlap. |
| `PageDown` / `PageUp` | Page through the current list, including hunks within a file. |
| `/` | Search the active PR, branch or hunk list. At the line level, open Find. Outside Zen, use `Ctrl+F` or `Cmd+F`. |
| `Ctrl+D` / `Ctrl+U` | Jump half a page down / up in the current list (half the visible window lines at Line level), extending visual range when active. |
| `Tab` / `Shift+Tab` | Cycle forward / backward through views at the current level, wrapping at both ends. While a line range is selected, Tab cycles composer modes instead of the file layout. |
| `V` | Toggle visual range selection where supported (commit range in Commits view; line range at Line level). |

Press `/` and type part of a branch name, PR title, `#number`, `@author` or PR branch. At the hunk level, search the current file’s hunk headers and added or removed text. Matching ignores case. Use ↑ and ↓ to select a result, Enter to jump, or Esc to keep your place. The search uses the PRs already shown by the sidebar filter.

For example, with two changes in `a.rs` and one in `b.rs`, pressing `J` twice from the first change reaches `b.rs`. A single `Ctrl+F` gets there directly. From there, `K` returns to the last change in `a.rs` and `Ctrl+B` returns to its first change.

## Per-view extra keys and selection actions

Individual levels and views can define extra keys for selecting or acting on content.

In **Commits** view (`Target` level):

1. Press `V` to anchor the current commit.
2. Use `J` and `K` to extend the commit range and preview the combined diff.
3. Press `L` (or `Enter`) to reach the first change in that commit range, or `Esc` / `V` to cancel back to a single commit.

At the **Line** level (under Unified, Split right, or Split left):

1. Press `V` (like Vim's visual-line mode) to enter line selection mode on the active pane. The composer opens under the selection on **Ask question**. It stays unfocused, so `J` and `K` still extend the range.
2. Use `J` and `K` to select the desired range of lines.
3. Use `Tab` and `Shift+Tab` to cycle the mode. The choices are **Ask question**, **Comment**, **Wait what**, and **Custom skill**. The field's tab is that same card. Dragging the line-number margin while Zen is on selects those lines in the same mode.
4. Press `Enter` to write in the field. `Enter` adds a line. `Ctrl+Enter`, `Cmd+Enter`, or the send icon stores it. `Escape` closes it. `L` still steps into the selection node, where `Tab` cycles the same modes.

## Zen mode and mouse synchronization

Because `Tab` / `Shift+Tab` and single-letter motion keys (`H`, `J`, `K`, `L`, `V`) would otherwise collide with standard desktop UI focus traversal and inputs, keyboard navigation lives behind an explicit **Zen mode** toggle (for example, a `Zen` toolbar button or `Alt+Z` / `Ctrl+Shift+Z`).

- **Outside Zen mode**: normal mouse and keyboard focus traversal behave untouched, with no floating overlay.
- **Inside Zen mode**: navigation shortcuts (including `Tab` / `Shift+Tab`) are captured before widgets paint so focus never jumps to toolbar inputs or buttons, and the floating navigation map appears on activity.
- **Mouse synchronization**: normal mouse interactions keep the navigation position synchronized silently in the background without popping up the floating navigation map. Selecting a branch moves the position to that branch, clicking a commit moves to that commit, opening a file moves to that file, and clicking a change hunk moves inside that file.

## Floating navigation map

Because level-and-view navigation is modal and hierarchical, the reviewer should always be able to see where they are and which key goes where. While Zen mode is active, a **floating navigation map** appears near the bottom center of the screen whenever navigation keys are used.

### What it shows

The map displays:

- The parent path to the left (`H`), including each parent's level and active view.
- The current node in the center, showing its active view and stacked sibling views reachable with `Tab` / `Shift+Tab`.
- A thin bar along the bottom of the center card shows your position in lists with two or more items. It fills as you advance and shrinks as you move back. In a partial diff, it counts only lines present on the active side.
- Sibling options above (`K`) and below (`J`), and child nodes to the right (`L`), annotated with their key hints.
- Real source locations (such as `main.rs:31` rather than opaque indices like `hunk (0)`) when inside a file, since reviewers care about file and line locations rather than hunk numbers.

Conceptual path example (showing the general tree, including an optional future `Projects` level above the current project):

```text
- Projects (H)
  - Reviewable (H)
    - PR add-vim-like-nav (H)
      - main.rs:31 (current, Unified)  |  Split right (Tab)  |  Split left (Shift+Tab)
      - main.rs:74 (J)
```

### Spatial layout

Rather than rendering as a flat text breadcrumb, the floating map lays out only its visible components directly over the code along the **up/down (`K`/`J`)** and **left/right (`H`/`L`)** axes, with `Tab` / `Shift+Tab` views stacked in **vertical Z-space** behind a large center rolling-wheel card and floating `K ▲` / `J ▼` keycaps positioned outside the card:

```text
                                               [ K ▲ ]

                                     ╭── ⇧Tab · Split left ────╮
                                   ╭─┴── Tab · Split right ────┴─╮
                                   │         ● Unified           │
                                   │  ┄┄┄ prev-2 (faded) ┄┄┄     │
                                   │     prev sibling            │
  ...  [ H: parent (level + view) ] ─ │  [ current item (reticle) ] │ ─ [ L: child ]  ...
                                   │  …/next.rs ───────────────  │
                                   │     next sibling            │
                                   │  ┄┄┄ next+2 (faded) ┄┄┄     │
                                   ╰─────────────────────────────╯

                                               [ J ▼ ]
```

Using the `main.rs` example above, when focused on `main.rs:31` inside `main.rs`, the center rolling wheel frames `main.rs:31` in its selection reticle with adjacent hunks curving toward the top and bottom edges, while `[ H: PR add-vim-like-nav ]` float to the left and `[ K ▲ ]` / `[ J ▼ ]` float above and below the card. When the next or previous hunk crosses into an adjacent changed file, a file-boundary divider line with a left-aligned compact path (for example `…/next.rs`) rolls along the 3D drum directly between the files.

### Component-only HUD, 3D rolling wheel, and bounded window

The floating map has no outer alpha backdrop, scrim box, or top uppercase title bar. Only its individual components (ancestor pills, recessed Z-space tabs, the center rolling-wheel card, child pill, and outside `K`/`J` keycaps) float directly over the code with subtle drop shadows. Inside the stationary center card, sibling items rotate smoothly on a 3D cylindrical rolling wheel (similar to an iOS calendar/date picker), scaling and fading smoothly along the curved top and bottom edges so large lists stay compact and legible without shaking the HUD on keystrokes.

### Auto-hide

The floating map stays out of the way when reading code or interacting with the mouse. It appears only on keyboard navigation input, fades away automatically after a short idle period (a few seconds), and pauses auto-hide while hovered.

### Visual hints for `Tab` view switching (vertical Z-space stack)

Views switched with `Tab` / `Shift+Tab` are orthogonal to both `H`/`L` (horizontal depth) and `J`/`K` (vertical siblings), so they are represented as a **vertical Z-space card stack** behind the current center card (similar to browser tabs or stacked index cards receding in depth). Each recessed card peeks slightly above the top edge of the card in front of it, showing its key label and view name (`Tab · Split right`, `⇧Tab · Split left`) on the exposed upper lip. Switching views animates the stack in depth (receding the outgoing card deeper while fading out on `Tab`, or dropping an incoming card onto the front from translucent to clear on `Shift+Tab`) while preserving the current line position and pulsing a side-specific fade-away highlight in the code view.

### Transitions and keystroke feedback

The HUD frame and cards stay stationary on keystrokes so nothing shakes or jitters. A single `J` or `K` moves the new row to the center. If you hold the key, each press selects the next row and the wheel shows that row. Switching depth (`H`/`L`) crossfades the wheel contents, and switching views (`Tab` / `Shift+Tab`) settles the Z-space tabs. When a navigation key is pressed, its in-map keycap badge highlights briefly and fades back to its resting state in place, without repeating the key press in a separate corner indicator. One tap starts the compare immediately. A hold starts one compare for the last row.

## Open questions

- **Multi-project root**: whether and when to add a `Projects` level above the current project if a single window ever hosts multiple repositories.
- **Selection node confirmation and cancellation**: exact keys to confirm an action (`Enter` or `L`), exit visual selection (`Esc` or `V`), and avoid conflicts when typing inside a comment draft, find bar, or other text input.
- **Auto-hide timing and sizing**: exact fade-out delay, fade-in animation, maximum visible neighbor count, and truncation/blur behavior on narrow windows.
