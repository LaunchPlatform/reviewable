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

## Floating navigation map

Because level-and-view navigation is modal and hierarchical, the reviewer should always be able to see where they are and which key goes where. A **floating navigation map** appears near the bottom center of the screen whenever navigation keys are used.

### What it shows

The map displays:

- The parent path to the left (`H`), including each parent's level and active view.
- The current node in the center, showing its active view and hinting at sibling views reachable with `Tab`.
- Sibling options above (`K`) and below (`J`), and child nodes to the right (`L`), annotated with their key hints.

Conceptual path example (showing the general tree, including an optional future `Projects` level above the current project):

```text
- Projects (H)
  - Reviewable (H)
    - PR add-vim-like-nav (H)
      - main.rs (current, Unified hunks)  |  Split hunks (Tab)  |  Lines (Shift+Tab)
        - hunk (0) (current)
        - hunk (1) (J)
```

### Spatial layout

Rather than rendering as a flat text breadcrumb, the floating map is laid out spatially along the **up/down (`K`/`J`)** and **left/right (`H`/`L`)** axes so the directional keys match what is on screen:

```text
                                         [ K: prev sibling ]
                                                  |
  ...  [ H: parent (level + view) ] -- [ Current (active view) ] -- [ L: child ]  ...
                                    ( Shift+Tab: prev | Tab: next )
                                                  |
                                         [ J: next sibling ]
```

Using the `main.rs` example above, when focused on `hunk (0)` inside `main.rs`:

```text
                                                                                                       [ K: prev hunk ]
                                                                                                              |
... [ H: PR add-vim-like-nav ] -- [ H: main.rs (Shift+Tab: Lines | Unified hunks | Tab: Split hunks) ] -- [ hunk (0) (current) ]
                                                                                                              |
                                                                                                       [ J: hunk (1) ]
```

And one level to the left (`H`), when focused on `main.rs` itself:

```text
                                                      [ K: prev changed file ]
                                                                 |
... [ H: PR add-vim-like-nav ] -- [ main.rs (Shift+Tab: Lines | Unified hunks | Tab: Split hunks) ] -- [ L: hunk (0) ]
                                                                 |
                                                      [ J: next changed file ]
```

(Exact grouping between the current node, its active view toggle, and adjacent columns will be refined during UI prototyping, keeping the left=`H`, right=`L`, up=`K`, down=`J`, center=`Tab` correspondence unambiguous.)

### Bounded window and edge fade

A real repository can have deep hierarchies, dozens of changed files, and many hunks. Showing the entire tree would overwhelm the screen, so the floating map renders only a small neighborhood around the current node (nearby levels horizontally and nearby siblings vertically). Nodes or labels that extend beyond the supported range blur and fade out cleanly at the edges.

### Auto-hide

The floating map stays out of the way when reading code. Once no navigation key has been pressed for a short period (a few seconds), the map fades away automatically, and reappears on the next navigation input.

### Visual hints for `Tab` view switching

The center (current) node can have multiple views cycled with `Tab`. The map should give a clear visual cue that other views exist and hint at the next (and/or previous) view. One idea to explore is a 3D perspective carousel / rotation effect where the active view faces forward and a small slice of the previous and next views peeks out behind or beside it.

### Transitions and keystroke feedback

Moving between views, sibling nodes, or levels should animate smoothly rather than snapping, so the reviewer can visually track the directional shift (`H`/`L` across levels, `J`/`K` between nodes, and `Tab` between views). When a navigation key is pressed, its keystroke indicator should briefly highlight and then fade back to its resting state to confirm the input.

## Open questions

- **Multi-project root**: whether and when to add a `Projects` level above the current project if a single window ever hosts multiple repositories.
- **View-switch visual treatment**: 3D perspective peek/rotation vs. simpler stacked cards or inline pills in egui.
- **Selection node confirmation and cancellation**: exact keys to confirm an action (`Enter` or `L`), exit visual selection (`Esc` or `V`), and avoid conflicts when typing inside a comment draft, find bar, or other text input.
- **Whole-file Vim motions**: which extra motions beyond `H`/`J`/`K`/`L` and `V` to support in line view (for example `Ctrl+D`/`Ctrl+U`, `gg`/`G`, `/`) and how they coexist with existing shortcuts (`Ctrl/Cmd+F`, browser-style Back/Forward tab history).
- **Auto-hide timing and sizing**: exact fade-out delay, fade-in animation, maximum visible neighbor count, and truncation/blur behavior on narrow windows.
- **Pointer interaction**: whether nodes in the floating map are also clickable, and how mouse clicks update the current level and view.
