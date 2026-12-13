# Keyboard navigation system

12 December 2026. This is a design note capturing the initial idea for keyboard-first navigation in Reviewable. None of this is implemented yet. See [design.md](design.md) for overall product intent, code addresses, comments, and skills.

## Goals

- Let a reviewer move through a review quickly without leaving the keyboard.
- Use Vim-inspired motion keys (`H`, `J`, `K`, `L`, `V`, etc.) without forcing strict 100% Vim semantics where review workflows want something clearer.
- Make the current location, available moves, and view modes discoverable on screen without permanently consuming layout space.

## Core concepts: levels and views

Navigation is built around two orthogonal axes: **levels** and **views**.

### Levels (horizontal hierarchy: `H` / `L`)

Levels represent nested scopes in a review, from coarse to fine (for example: Project -> PRs / Branches -> Changed files -> Hunks or Lines -> Selection).

- `L` (right) drills down into the next level from the currently selected item. For example, pressing `L` from the PRs / Branches level enters that branch's changed files.
- `H` (left) steps back out to the parent level.
- `J` (down) and `K` (up) move between sibling items at the current level (for example, moving between changed files, or between hunks).

### Views (same level, different modes: `Tab` / `Shift+Tab`)

A single level can expose multiple **views** (modes) for the same item. `Tab` cycles forward through the views available at the current level without changing depth, and `Shift+Tab` cycles backward (wrapping around at both ends).

For example, when a file such as `main.rs` is selected, views cycle in this order:

1. **Unified hunks** (default): unified diff view where `J` and `K` jump from hunk to hunk. Moving past the last hunk of a file steps to the first hunk of the next changed file; moving before the first hunk steps to the last hunk of the previous changed file.
2. **Split hunks** (`Tab`): side-by-side split diff view with the same hunk-to-hunk `J` / `K` navigation across files.
3. **Lines** (`Tab`): whole-file / line-by-line view where movement behaves like Vim inside a file (line by line, page by page, and visual line selection with `V`).

Because cycling wraps around, pressing `Shift+Tab` from **Unified hunks** jumps straight back to **Lines**.

## Initial level hierarchy

For the first version, the **current Project** is the root of the tree. Switching between different projects inside the same window is deferred for later; the model still allows adding a `Projects` level above the current project if multi-project windows are introduced.

```text
Project (current root)
├── PR(s) / Branches  <--[Tab]-->  Commits
│   └── Changed files  (J / K between files)
│       └── File  (e.g. main.rs)
│           ├── Unified hunks (default)
│           │   └── Hunks  (J / K between hunks, crossing file boundaries)
│           ├── Split hunks  [Tab]
│           │   └── Hunks  (J / K between hunks, side-by-side)
│           └── Lines  [Tab]  (Shift+Tab from Unified hunks)
│               └── Lines  (Vim-like line / page motion; V to select)
│                   └── Selection node  (V -> J/K -> L)
│                       └── Comment  <--[Tab]-->  Ask AI  <--[Tab]-->  Wait what  <--[Tab]-->  Custom skills
```

## Keybindings overview

| Key | Role |
| --- | --- |
| `H` | Move left to the parent level. |
| `L` | Move right into the child level (or into the selection node after selecting). |
| `J` / `K` | Move down / up between siblings at the current level, or extend a selection in selection mode. |
| `Tab` / `Shift+Tab` | Cycle forward / backward through views (modes) at the current level, wrapping at both ends. |
| `V` | View-specific selection mode where supported (for example, line selection in Lines view). |

In whole-file / line view, additional Vim-style motions (line-by-line, page-by-page, etc.) apply while staying consistent with the level/view model.

## Per-view extra keys and selection actions

Individual views can define extra keys for selecting or acting on content.

In **Line view**:

1. Press `V` (like Vim's visual-line mode) to enter line selection mode.
2. Use `J` and `K` to select the desired range of lines.
3. Press `L` to step right into the **Selection node** for that range.
4. Use `Tab` inside the Selection node to switch between available actions:
   - **Comment** (add a review note on the selection)
   - **Ask AI**
   - **Wait what**
   - Other user-defined custom skills (see [MCP and skills](design.md#mcp-and-skills))

## Zen mode and mouse synchronization

Because `Tab` / `Shift+Tab` and single-letter motion keys (`H`, `J`, `K`, `L`, `V`) would otherwise collide with standard desktop UI focus traversal and inputs, keyboard navigation lives behind an explicit **Zen mode** toggle (for example, a `Zen` toolbar button or `Alt+Z` / `Ctrl+Shift+Z`).

- **Outside Zen mode**: normal mouse and keyboard focus traversal behave untouched, with no floating overlay.
- **Inside Zen mode**: navigation shortcuts (including `Tab` / `Shift+Tab`) are captured before widgets paint so focus never jumps to toolbar inputs or buttons, and the floating navigation map appears on activity.
- **Mouse synchronization**: normal mouse interactions always keep the navigation position synchronized in the background (and update the minimap if Zen mode is active). Selecting a branch moves the position to that branch, clicking a commit moves to that commit, opening a file moves to that file, and clicking a change hunk moves inside that file.

## Floating navigation map

Because level-and-view navigation is modal and hierarchical, the reviewer should always be able to see where they are and which key goes where. While Zen mode is active, a **floating navigation map** appears near the bottom center of the screen whenever navigation keys are used.

### What it shows

The map displays:

- The parent path to the left (`H`), including each parent's level and active view.
- The current node in the center, showing its active view and stacked sibling views reachable with `Tab` / `Shift+Tab`.
- Sibling options above (`K`) and below (`J`), and child nodes to the right (`L`), annotated with their key hints.
- Real source locations (such as `main.rs:31` rather than opaque indices like `hunk (0)`) when inside a file, since reviewers care about file and line locations rather than hunk numbers.

Conceptual path example (showing the general tree, including an optional future `Projects` level above the current project):

```text
- Projects (H)
  - Reviewable (H)
    - PR add-vim-like-nav (H)
      - main.rs (current, Unified hunks)  |  Split hunks (Tab)  |  Lines (Shift+Tab)
        - main.rs:31 (current)
        - main.rs:74 (J)
```

### Spatial layout

Rather than rendering as a flat text breadcrumb, the floating map is laid out spatially along the **up/down (`K`/`J`)** and **left/right (`H`/`L`)** axes, with `Tab` / `Shift+Tab` views stacked in **vertical Z-space** behind the active center card:

```text
                                         [ K: prev sibling ]
                                                  |
                                     ╭── ⇧Tab · Lines ─────────╮
                                   ╭─┴── Tab · Split hunks ────┴─╮
  ...  [ H: parent (level + view) ] ─ [ ● Unified hunks / Current ] ─ [ L: child ]  ...
                                                  |
                                         [ J: next sibling ]
```

Using the `main.rs` example above, when focused on `main.rs:31` inside `main.rs`:

```text
                                                                        [ K: prev file ]
                                                                               |
                                                               ╭── ⇧Tab · Lines ──────╮
                                                             ╭─┴── Tab · Split hunks ─┴─╮
... [ H: PR add-vim-like-nav ] -- [ H: main.rs ] -- [ ● Unified hunks / main.rs:31 ]
                                                                               |
                                                                        [ J: main.rs:74 ]
```

And one level to the left (`H`), when focused on `main.rs` itself:

```text
                                              [ K: prev changed file ]
                                                         |
                                            ╭── ⇧Tab · Lines ──────╮
                                          ╭─┴── Tab · Split hunks ─┴─╮
... [ H: PR add-vim-like-nav ] -- [ ● Unified hunks / main.rs ] -- [ L: main.rs:31 ]
                                                         |
                                              [ J: next changed file ]
```

### Borderless HUD, bounded window, and edge fade

The floating map should not sit inside a hard-edged box boundary. Instead, it floats generously over the code like a video-game minimap, with a soft feathered backdrop and blurred/faded edges that dissolve into the surrounding UI. Because a real repository can have deep hierarchies, dozens of changed files, and many changes, the map renders only a small neighborhood around the current node (nearby levels horizontally and nearby siblings vertically) and fades distant items smoothly at the edges.

### Auto-hide

The floating map stays out of the way when reading code. Once no navigation key has been pressed for a short period (a few seconds), the map fades away automatically, and reappears on the next navigation input (pausing auto-hide while hovered).

### Visual hints for `Tab` view switching (vertical Z-space stack)

Views switched with `Tab` / `Shift+Tab` are orthogonal to both `H`/`L` (horizontal depth) and `J`/`K` (vertical siblings), so they are represented as a **vertical Z-space card stack** behind the current node (similar to browser tabs or stacked index cards receding in depth). Each recessed card peeks slightly above the top edge of the card in front of it, showing its key label and view name (`Tab · Split hunks`, `⇧Tab · Lines`) on the exposed upper lip. Switching views animates the incoming card smoothly forward into full size and brightness while the previous card recedes.

### Transitions and keystroke feedback

Moving between views, sibling nodes, or levels animates smoothly rather than snapping, so the reviewer can visually track the directional shift (`H`/`L` across levels, `J`/`K` between nodes, and `Tab` / `Shift+Tab` in Z-space between views). When a navigation key is pressed, its in-map keycap badge highlights briefly and fades back to its resting state in place, without repeating the key press in a separate corner indicator.

## Open questions

- **Multi-project root**: whether and when to add a `Projects` level above the current project if a single window ever hosts multiple repositories.
- **Selection node confirmation and cancellation**: exact keys to confirm an action (`Enter` or `L`), exit visual selection (`Esc` or `V`), and avoid conflicts when typing inside a comment draft, find bar, or other text input.
- **Whole-file Vim motions**: which extra motions beyond `H`/`J`/`K`/`L` and `V` to support in line view (for example `Ctrl+D`/`Ctrl+U`, `gg`/`G`, `/`) and how they coexist with existing shortcuts (`Ctrl/Cmd+F`, browser-style Back/Forward tab history).
- **Auto-hide timing and sizing**: exact fade-out delay, fade-in animation, maximum visible neighbor count, and truncation/blur behavior on narrow windows.
