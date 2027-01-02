# UI components and the storybook

A component is a widget that paints from borrowed props and reports what the user did. It does not read `ReviewApp`, `RepositorySession`, or `Cmd`. The review window and the storybook host the same code. This page lists the components, describes the pattern, and explains how to add a story.

In a devenv shell, `storybook` is shorthand for `cargo run --features storybook --bin storybook --`. On Linux both forms use the shell’s Cargo runner to load the GUI libraries.

```sh
devenv shell -- storybook --review --component "Tool dock" --story "Thinking" --component "Tool dock" --story "Linked chat"
```

## Choosing coverage for code interactions

Use Storybook for distinct visual states and interactions. For example, a
loading indicator, an unavailable type and a rendered signature each show a
different state. Use controlled analysis results when demonstrating them.

Test language rules such as keyword recognition, Unicode boundaries and
receiver resolution in analysis or symbol tests. Use file view and diff view
integration tests to verify the actions in the symbol hover toolbar and the
destination of a definition jump. A new grammar or syntax regression only needs a story
when it introduces a distinct UI state or interaction.

## Layout

```text
src/ui/kit.rs              fonts, icons, layout, resize handles and shared control exports
src/ui/kit/                buttons, actions, choices, selectable rows, annotations and motion
src/ui/sidebar.rs          PRs / Git / Files / Search tab switcher, file tree, changed-file row layout
src/ui/branch_picker.rs    searchable branch dropdown popup
src/ui/commits.rs          Git sidebar view: searchable branch switcher, commit list, adjustable changed-files split
src/ui/project_search.rs    VSCode-style project-wide search sidebar view with virtualized grouped results
src/ui/tab_bar.rs          Tabs and the document toolbar’s Back and Forward controls
src/ui/minimap/            async code mini-map rail (single or dual split bars) with clickable hunks
src/ui/find/               find bar: search engine, FindState reducer, bar widget
src/ui/command_panel.rs    command panel: files, git diffs, and window commands
src/ui/nav/                keyboard navigation: NavState reducer, floating navigation map
src/ui/hover_toolbar.rs    the floating bar over a hovered name
src/ui/sticky_scope.rs     pinned scope names over the code viewport
src/ui/ai/                 chats, notes, model setup and the AI request console
src/ui/tool_dock.rs        tool rail, detached windows, drag targets and tool divider
src/ui/inspection.rs       symbol inspection, source panes and change classifiers
src/ui/call_path.rs        call path file map, CallPathView
src/ui/call_path/          layered and radial file maps, target focus, animated branch expansion, layout transitions and ordered call routes
src/ui/inline_annotations.rs  line annotations and threaded replies
src/ui/inline_annotations/thread.rs    shared PR and Storybook thread, line links, avatars and reply controls
src/ui/pulls/reviews.rs    GitHub pending reviews and verdicts
src/ui/project_menu.rs     project commands, recent checkouts and theme selection
src/ui/folder_picker.rs    the "Open project" window
src/ui/drop_overlay.rs     the OS drag-and-drop folder overlay
src/ui/progress.rs         non-reflowing status-bar, floating overlay, and modal progress widgets
src/ui/cli_install.rs      the optional `revw` CLI command installer page
src/ui/about.rs            the bottom-bar version button and "About Reviewable" dialog
src/ui/settings.rs         settings editor tab: theme, fonts, sizes, and the Zen navigation map
src/ui/app/events.rs       every component event to Cmd, in one place
src/ui/fixtures.rs         shared fixture data (cfg test or feature "storybook")
src/ui/stories/            one file of stories per component, Story registry, Browser
src/bin/storybook.rs       opens a window on stories::Browser
```

The code view (`src/ui/text_view/`) stays app code. It reads the session directly and is not a component.

## The pattern

1. The host builds props that borrow its own state: `SidebarProps { tab, repo: Some(SidebarRepo { changes: &session.changes, .. }) }`. Anything expensive is computed before paint. The folder picker gets a listing read when the folder changed, and the call-path diagram gets a `CallPathView` laid out when the path was stored.
2. `show(ui, &props)` paints and returns the component's own event type: `SidebarEvent`, `TabBarEvent`, and so on. A component with more than one output returns a report, such as `ToolDockReport { dock_event, tab, events, node_hover }` or `HoverToolbarReport { rect, event }`.
3. The host applies the events. In the review window, `app::events` maps them to `Cmd` in one function per component. A component that owns window state has a small reducer: `ToolDockState::on_event` handles Hide, Expand, Restore, and the divider share, and `FindState::on_report` handles the find bar. `FolderPicker` in `src/ui/app/picker/host.rs` owns the folder picker's state and background listing, lends props and input through `view`, and returns errors for the host to show.
4. A click that depends on Ctrl or Cmd reports the modifier (`command: bool`). The host decides what it means, for example a new tab.

The find bar owns its keyboard scope. Enter and Escape go to the bar while its field has focus, or while the pointer is over the bar and no other widget had focus when the frame began. The host does not pass in the ids of other fields.

Widget ids are salted from the `Ui` the host passes (`ui.make_persistent_id`, `id_salt`), never from a global `Id`. Two hosts, two stories, or the two inspection panes do not share widget memory. Wrap the call in `ui.push_id(...)` when one window shows a component more than once; Inspection does this for each pane's diagram.

## Choosing a shared control

| Need | Production API | Storybook group |
| --- | --- | --- |
| Ordinary action or enabled/disabled button | `ui.add(kit::button(label))` or `ui.add_enabled(ready, kit::button(label))` | Buttons |
| Small text or custom layout | `kit::small_button` or `kit::animated(egui::Button::new(label).truncate())` | Buttons |
| Toolbar action | `kit::icon_button` or `kit::compact_icon_button` with a readable tooltip | Buttons |
| Icon and text | `kit::action_label` for one color, `kit::icon_label` for a separately tinted glyph | Action label |
| Primary form action | `kit::primary` with `Readiness` | Primary button |
| Secondary controls on a card or rectangle | Sample `kit::HoverActions` once per group and reserve the same space throughout the fade | Hover actions |
| One flag or a mutually exclusive group | `kit::choice::toggle` or `kit::choice::group` | Choices |
| Truncated list item or custom row | `kit::row::RowState::show` or `paint_over` | Selectable row |
| Draggable divider | `kit::drag_handle` with a fixed hit rectangle | Resize handle |

Use the ordinary button wrapper for controls with a standard frame. For a custom fill, pass the color separately to `kit::filled_button`. Keep specialized split controls and custom hit regions in their host. To share the hover effect, pass the response ID and hover state to `kit::interaction`. A selected control uses `kit::selection` so it starts in the correct state on first paint.

The new fades use the theme animation duration capped at 140 ms. Setting it to zero applies the final state immediately. The cache drops entries after a missed frame. Only transitions request further frames. Keep changing colors out of text layout jobs where possible and skip clipped text construction after allocating the row. This keeps keyboard navigation and scroll targets available.

## Components and stories

| Component | Props in | Events out | Stories |
| --- | --- | --- | --- |
| Sidebar (`sidebar::show`) | `SidebarProps`, `SidebarRepo`, `ProjectSearchProps` | `SidebarReport` (`SidebarEvent`, `ProjectSearchReport`) | No repository; Git tab (counts, rename, binary); Long paths, narrow sidebar; No changed files; Deep file tree; Search tab |
| Git view (`commits::show`) | `CommitsProps` | `CommitsEvent::{SelectBranch, Refresh, Pull, Fetch, ClickCommit, SwapSelection, ClearSelection, LoadMore, Change, StepHunk, SidebarUpperHeightShare}` | Default branch diff; Single commit selected; Two commits compared; Many searchable branches; Narrow sidebar; More commits available; Empty history |
| Project search (`project_search::show`) | `ProjectSearchProps`, `ProjectSearchRepo` | `ProjectSearchReport` (`ProjectSearchEvent::{QueryChanged, ToggleCase, ToggleWord, ToggleFilters, IncludeChanged, ExcludeChanged, Submit, Clear, Cancel, ToggleFileCollapsed, CollapseAll, ExpandAll, OpenHit}`) | No repository; Empty query; Matches across files; Searching in progress; No results found; With include and exclude filters; Capped results |
| Tab bar (`tab_bar::show`) | `TabBarProps`, built by `TabBarLabels::of(&TabStrip)` | `TabBarEvent::{Back, Forward, Earlier, Later, Select, Move, Close, Menu}` | One tab, no history; Active review and other tabs; Several tabs; Back and forward menus |
| Mini-map (`minimap::show`) | `MinimapProps { annotations, reveal, data, alternate, unified_to_split, load_state, viewport, active_hunk_line, hunk_flash }` | `MinimapEvent::{JumpToHunk, JumpToAnnotation, ScrollToRow, ScrubFraction, Cancel}` | Unified and Split transition; Unified diff; Split diff (two bars); Large file with tiny hunks; Read-only file; Loading |
| Find bar (`find::show`) | `FindModel` from `FindState::model` | `FindReport` (`FindEvent`s, chrome) | Empty query; Current match; Two matches on a line; Split view; Next and previous; Close |
| Command panel (`command_panel::show`) | `CommandPanelProps` | `CommandPanelReport` (`CommandPanelEvent::{Query, Mode, Select, Accept, Close}`) | Files; Diffs; Commands; Zen mode HUD; No workspace; No matches |
| Navigation map (`nav::show`) | `NavMapModel` from `NavState::model` | `NavMapReport` (`NavMapEvent::Key`, rect, hover) | Interactive sandbox; Unified hunks; Split right & left; Line cursor; Free-form cursor; Visual text selection; Visual line selection; Selection actions; Branches and commits |
| Hunk actions (`CodeState::show_hunk_actions`) | Changed line numbers in the unified or split gutter | Ask AI or Comment on the changed lines on that side | Hover or drag line numbers |
| Symbol hover toolbar (`hover_toolbar::show`) | `HoverToolbarProps { token, previous, offer }` and an optional type hover header | `HoverToolbarReport { rect, event: CallPath, References, Definition, TypeDefinition, Explain, Retry or Dependencies }` | Rust type on hover, Signature updates, Above the name, Below the name at the top edge, References only, References and Explain, Missing Rust dependencies, Missing Cargo workspace lockfile, Interrupted navigation refresh |
| Sticky scopes (`sticky_scope::show`) | `StickyScopeProps { viewport, lines, text_inset, row_height, avoid, edge, column_left }` | `StickyScopeReport { rect, event: Activate { index } }` | Three innermost scopes, Split focus with review comment, Method under a pinned impl |
| Inspection panel (`inspection::show`) | `ToolDockState`, `InspectionProps`, `InspectionRepo` | `ToolDockReport` (dock event, selected tab, `InspectionEvent`s, node hover) | Empty; Single; Stacked; Expanded; With graph; Many definitions |
| Test filter (`ai::widgets::test_filter`) | Shared inspection visibility | Toggle test callers and references | Symbol inspection → Test filter, Tool dock → Caller navigation, Reference filters |
| Call path (`call_path::show`) | `CallPathProps { view: &CallPathView, editor_symbol }` | `CallPathReport` (`CallPathEvent::{Open, Retarget, CycleEdge}`, node hover) | File map, Hop sequence, One caller; Several paths; Shared edge; Recursive visit; No callers; Scan stopped early |
| References (`references::show`) | `ReferenceProps { list: &ReferenceList }` | `ReferenceReport` (`ReferenceEvent::{OpenDefinition, OpenSite}`) | Reads and writes; Calls and values |
| Annotation card (`kit::AnnotationKind::show`) | Review comment or AI annotation, content | Code-aligned content with a gutter accent and shared reading width, with optional full width | Annotation identity, AI annotation and review comment, Both sides annotated |
| Inline annotation (`inline_annotations::paint_inline_block`) | `InlineAnnotationUi` | Updates the draft and requests immediate publication or addition to a pending GitHub review | AI annotation and review comment → New annotation |
| Review thread (`inline_annotations::thread::show`) | `Controls`, body and replies | Collapse, expand, resolve, reopen | Upstream comments, Pending GitHub review |
| PR stack (`pulls::view::stack`) | `State`, `Pull`, `Details` | Open a sibling PR inside Reviewable, even if absent from the open list. Ctrl/Cmd-click or middle-click opens a new tab. | PR stack → Open dependencies, Merged dependency, After merge, Long titles and draft |
| PR review (`pulls::view::review_panel`) | `State`, `Details` | `Summary`, `SetVerdict`, `SubmitReview` | Pending GitHub review |
| Document modes (`document_modes::show`) | Fullscreen document bounds excluding the minimap and `Props` | Toggle Zen mode, exit fullscreen, open About in a preview build | Fullscreen exit hint |
| Project menu (`project_menu::show`) | `Header` | Browse, reload, open recent, go to, open page, toggle Zen and full screen, change theme | Review toolbar, Commands and recent projects, Zen toolbar, Open project |
| Folder picker (`folder_picker::show`) | `FolderPickerProps { folder, pending_label, loading }` | `FolderPickerEvent::{Up, Enter, Choose, Cancel, Close}` | Home folder; Empty folder; Unreadable folder; Long listing; Loading folder |
| Drop overlay (`drop_overlay::show`) | `DropOverlayProps { rect, preview }` | none (overlay only) | Folder; Unknown path; Not a folder; Multiple items |
| Progress (`progress::show_status`, `progress::show_overlay`, `progress::show`) | `ProgressProps { title, detail, fraction, cancel_label }` | `ProgressEvent::Cancel` | Status bar (with cancel); Status bar (quiet, no cancel); Floating overlay (Zen mode); Modal banner (determinate); Modal banner (indeterminate) |
| CLI installer (`cli_install::show`) | `CliInstallProps { status, feedback, path_hint, busy: Option<CliProgressView> }` | `CliInstallEvent::{Install, Uninstall, Refresh, Cancel}` | Not installed; Installing; Installed; Not on PATH; Outdated target; Conflict on PATH |
| About (`about::show`, `about::show_version_button`) | `AboutProps` | `AboutEvent::Close`, `VersionBadgeEvent::Clicked` | About dialog; Status bar version |
| Settings (`settings::show`) | `SettingsProps` | `SettingsEvent::{Theme, InterfaceSize, CodeSize, InterfaceFont, CodeFont, ZenHud, PrPageWidth, CustomPrWidth, RestoreDefaults}` | Defaults; Large code, map hidden |

## Finding a story

The sidebar groups independent controls under **Components**, combined views under **Integrations**, and shared design values under **Foundations**. Use the buttons beside **Catalog** to expand or collapse all folders in the current results. Right-click a folder to expand or collapse just that branch, including its subfolders. Ctrl-click (Cmd-click on macOS) expands a folder and all its descendants. Click normally to toggle only that level. Drag the sidebar divider to resize it. Badges beneath each story show its purpose tags.

Try **Branch picker** to filter and select branches, **File icons** to check Seti glyphs in both themes, or **Chat bubble** to edit a question. **Comment composer** simulates posting locally. Hover over **Review thread** to resolve or collapse a discussion.

Type `#` to see tag suggestions. Narrow them by typing, then click a suggestion or use the arrow keys and Enter or Tab. Click a colored badge beneath a story or beside its preview title to toggle an exact tag such as `#stack`. Selected tags appear as pills inside the search field. An exact tag becomes a pill immediately. If a longer tag starts with the same name, press Space to choose the shorter one. Click its **×** to remove just that tag, or press Backspace with no text left to remove the last pill. Matching stories must have every selected tag. Add `integrations` in search to narrow that list to pages. Filtering keeps the current preview open. Click **×** beside the field or press Escape in the search field to clear all terms and reveal the current story again. **Foundations → Tag badges** shows the full palette of catalog tags.

In **Pull requests → Search open PRs**, GitHub stacks appear together, starting with the PR closest to the base branch. Hover over a stack icon to see its stack number. Filter by `#159` to see how the position stays relative to the full stack.

Open **PR stack** to inspect the diagram on its own. Adjust the width and click a sibling to see which PR would open. **PR stack pages** shows the same diagram in the full overview and merge confirmation. Search for `#status` to compare **Badge and reviewer decisions** with the review status pages. Other PR sections cover changes, actions and review.

Mermaid examples are grouped by flows, models, planning, charts, maps, and sequences. The original category names, including `Mermaid diagrams` and `Pull requests`, still work in search and with `--component`.

Each section has a distinct Phosphor icon. When adding a group, choose its icon in `group_icon` in `src/ui/stories/mod.rs`. Search by folder, group, title or tag. Each word matches letters in order, ignoring case. For example, `plrq mrgd` finds merged pull request stories.

## Colors

Open **Foundations → Colors** to inspect the active theme. Select a swatch to copy its hex value. The samples use the same color definitions as the application. Use `kit::AnnotationKind` for annotation colors, icons, labels and card frames. The source of the annotation determines its identity even on a deleted line.

| Meaning | Header and actions | Minimap |
| --- | --- | --- |
| AI annotation | Violet sparkle | Violet marker with a small cross and a line |
| Review comment | Amber speech bubble | Amber marker with two text lines |
| Added or deleted source | Green or red line label | Green or red hunk stripe |

The hue stays the same across themes. The light theme uses darker ink. **Code annotations → AI annotation and review comment** shows both kinds in code. **Mini-map → Split diff (two bars)** shows both markers on the live rail. Hover a marker for its name or click to jump.

## Tool dock

Run `cargo run --features storybook --bin storybook -- --component "Tool dock"`. The application and stories share the tab reducer, header, mode buttons, AI annotation card, model selector and submission controls. These stories use local examples and scripted replies. They do not change the review shell or contact a model.

- **Reference filters** and **Caller navigation** use the existing widgets. Toggle Reads or Writes, or click the arrow from helper to target twice to visit both calls.
- In **Code annotations → AI annotation and review comment**, choose **New annotation** to open **Ask AI** with a fixture model. Switch to **Review comment**, discard the empty draft and open another annotation. It should reopen in **Review comment**. Type a draft and switch between **Review comment** and **Ask AI** by clicking or pressing **Tab**. Both modes keep the text.
- In **Code annotations → Inline question**, hover over the highlighted question or tab to its copy icon. Copy preserves the full text, including line breaks, even when a queue preview only shows the first line.
- In **Code annotations → Ask AI question**, try **Shift+Enter** for a line break, then **Enter** or **Send** for a simulated request. Clear the draft to disable sending. Use a narrow window to put the button below the model picker.
- In **Thinking**, step from Waiting through Answered. Expand the latest tool to see the ordered calls and their statuses. The list stays open as the answer arrives. Tool arguments and results stay in AI request console.
- In **Chat bubble** → **Explain selection**, the request, linked source and selected text share one highlighted block. Click the source to test the link.
- In **Quote pills** → **Multiple sources**, type a question and remove one quote with **×**. The other quote and the question stay in the composer. Use **Restore quotes** to repeat the check.
- In **Inspection and AI** → **Title bars**, hover over a heading or tab to an action. The controls fade in without shifting the heading. The detached example shows only the inward arrow.
- In **Linked chat**, drag AI by its grip or toolbar icon. The preview fills the tool dock and Inspection stays hidden. Drag the Inspect button into the tool dock to preview a stack, then drop it above or below AI.
- In **Linked chat**, click the ellipsis below the question to reveal the answer and its tool history. Hover over the card or tab to its top-right caret to expand or collapse both. Hover over the filename for the full path. Click the filename to visit the selection or **Asked in code** to open the annotation. Expand **Thinking** to inspect the details above the answer. Then select Parser and then References. The dot stays on Parser. Submitting the inline reply sends it to Parser. The underlined model name returns to the original Cache lookup conversation. Hover over the AI title bar to reveal its controls. Pop out the panel, then hover over its title bar and click the inward arrow to dock it again.
- In **Pop-out windows**, pop out AI, hide Inspection, select **Split** and hover over the inline annotation. The header buttons and timestamp should fade fully into view, then fade away when you leave the card.
- In **Dismissed annotation**, the file link visits the source line. Restore in code brings the annotation back.
- **Expanded chat** fills the story area. Restore the split view with the corners button and drag the divider to change the panel width.

## Diff viewport

Git and pull requests both draw through `text_view::paint_document`. Put new viewport behavior there or on its `CodeState`. The Git host supplies checkout navigation, history and session state. The PR host supplies reviewed revisions, sparse source, comparison-specific notes and the mapping between file hunks and review-wide navigation.

A layout change has two different times. The header changes the target immediately. The painted rows switch to Split at the start of opening and back to Unified at the end of closing. Use `CodeState::begin_layout` before interpreting input and `painted_mode` for row coordinates. The shared painter samples the same clock, so a host cannot accidentally skip animation. A navigation request can override the default viewport anchor.

The minimap worker prepares both layouts in one generation. The rail uses the same reveal as the panes, including reversals. Keep hit testing and the viewport lens in the same coordinates as the visible bars. A change of layout alone should never start a worker or replace a texture. Each inline thread gets an amber card below its code row. Split bars reserve the same space on both sides and show the card in its own pane. Clicking a card scrolls to that thread, even when several share a line. The rail slices the cached image at the viewer’s thread positions so comments can change without rebuilding the bitmap.

Run `cargo run --features storybook --bin storybook -- --story "Unified and Split transition"` to see a deletion that changes the rail height. Disable repetition to test manual reversals. The shared frame tests live in `src/ui/text_view/patch/transitions.rs`.

## Fixtures

`src/ui/fixtures.rs` builds the data stories and tests share: a diff with N hunks (`regions_diff`), changed files of every stat kind (`changes`), a working tree from paths (`tree`, `deep_paths`), tab views (`view`), symbols, cursor lookups, call paths and their laid-out views, a symbol index, review comments, and a file session for app tests. It is compiled for tests and for the `storybook` feature only.

## Adding a story

Stories are compiled only with the `storybook` feature. Give new widgets a standalone story under a focused component heading. Add page stories separately when the surrounding workflow also needs coverage.

1. Write a type that holds the story's state and implements `StoryState`. Build the data with `ui::fixtures` and apply the component's events the way the app would:

   ```rust
   struct Fixture { open: bool }

   impl StoryState for Fixture {
       fn ui(&mut self, ui: &mut egui::Ui) {
           let props = AboutProps::current();
           if let Some(VersionBadgeEvent::Clicked) =
               crate::ui::about::show_version_button(ui, props.version)
           {
               self.open = !self.open;
           }
           if self.open && crate::ui::about::show(ui, &props) == Some(AboutEvent::Close) {
               self.open = false;
           }
       }
   }
   ```

2. Register it in that component's `stories()` list in `src/ui/stories/<component>.rs`:

   ```rust
   Story {
       folder: "Components/Application",
       group: "About",
       tags: &["info"],
       name: "Status bar version",
       make: || Box::new(Fixture { open: false }),
   }
   ```

   A new component also adds its `stories()` to `ui::stories::all()`. Separate parent folders with `/`. The group is the last folder. Keep group and story name pairs unique for CLI shortcuts. The tree collects stories by path and keeps registration order within each group. Reuse short tags for purposes or states such as `search`, `loading` and `layout`.

3. Run it:

   ```bash
   cargo run --features storybook --bin storybook
   cargo test --workspace --all-features --locked
   ```

   The test `every_story_paints_a_few_frames` builds every registered story and paints it headless with `run_story` for a few frames. A story that panics fails `cargo test`. Picking a story in the browser builds it fresh.

## Not done yet

- The inline annotation edits `InlineAnnotationUi` through mutable references instead of returning events.
- `InspectionRepo` borrows the whole `SymbolIndex` for its status line.
- The code view, including the unified deletion frame, is app code with no stories.
