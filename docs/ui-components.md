# UI components and the storybook

A component is a widget that paints from a borrowed model and reports what the user did. It does not read `ReviewApp`, `Session`, or `Cmd`. The review window and the storybook host the same code. The find bar (`reviewable::ui::find`) is the first component built this way. This page describes the pattern and how to add a story.

## Layout

```text
src/ui/kit.rs              install_fonts, phosphor_icon, icon_button (pub)
src/ui/find/mod.rs         public surface of reviewable::ui::find
src/ui/find/search.rs      search over (row, side, text) cells; no egui
src/ui/find/state.rs       FindState, FindAction, the reducer
src/ui/find/bar.rs         FindModel, show, FindEvent, FindReport, FindChrome
src/ui/text_view/cells.rs  painted_cells, line_at, PaneFrame (crate-private)
src/ui/app/find_bar.rs     glue: the only find code that reads Session
src/ui/stories/            Story registry, run_story, Browser (feature "storybook")
src/bin/storybook.rs       opens a window on stories::Browser
```

Before this change, `ui/find.rs` was one 1,219-line file. It walked `Center` and `DiffMode` itself, stored the pane rects, and had its own copy of the glyph lookup. The storybook binary carried 377 lines of stories, a second font install that left out the file-type icon font, and a line filter that counted lines instead of matches.

## The pattern

Each frame has five steps:

1. The host asks the state for a model: `state.model(&matches, anchor)`. It is `None` while the bar is closed. The host fills in settings that only it knows, such as `clear_scrollbar`.
2. `show(ui, &model)` paints and returns a `FindReport`. The report holds the user's `FindEvent`s (`Query`, `Case`, `Step { backward }`, `Close`), `took_focus`, and the `FindChrome` it painted (rect, cursor, field id).
3. `state.on_report(&report, match_count)` applies the report. `Step` has no count. The reducer takes the count the model had, so the widget never decides how matches wrap.
4. Host inputs that do not come from the bar are `FindAction`s (`Open`, `Focus`, `View`), applied with `state.on_action`.
5. The engine (`search`) takes cells, not a document. The host decides which cells exist. For the review window that is `text_view::painted_cells`, the cells the code view paints, in paint order.

The widget owns its own keyboard scope. Enter and Escape go to the bar while its field has focus, or while the pointer is over the bar and no other widget had focus when the frame began. The host does not pass in the ids of other fields.

Widget memory (the text field, the area) is salted from the `Ui` the host passes, so two hosts, or two stories, do not share it. Wrap the call in `ui.push_id(...)` when one window shows the component more than once.

## Public API of `reviewable::ui::find`

The path is the same. The types changed:

| Before | After |
| --- | --- |
| `FindOut` (one enum for everything) | `FindEvent`, `FindAction`, `FindReport`, `FindChrome` |
| `apply(&mut state, &out)` | `state.on_event`, `state.on_action`, `state.on_report` |
| `show(ui, &model) -> Vec<FindOut>` | `show(ui, &model) -> FindReport` |
| `FindModel { open, anchor: Option<Rect>, keys_blocked, .. }` | `FindModel { anchor: Rect, .. }`, built by `FindState::model` |
| none | `search`, `find_in_line`, `TextHit`, `FindPlace::side` |

## Adding a story

Stories are compiled only with the `storybook` feature.

1. Write a type that holds the story's state and implements `StoryState`:

   ```rust
   struct MyFixture { state: MyWidgetState }

   impl StoryState for MyFixture {
       fn ui(&mut self, ui: &mut egui::Ui) {
           // Optional story controls (buttons that send host actions), then the widget.
           let report = my_widget::show(ui, &self.state.model());
           self.state.on_report(&report);
       }
   }
   ```

2. Register it in that component's `stories()` list in `src/ui/stories/<component>.rs`:

   ```rust
   Story { group: "My widget", name: "Empty", make: || Box::new(MyFixture::new()) }
   ```

   A new component also adds its `stories()` to `ui::stories::all()`. Keep a group's stories next to each other. The browser starts a new heading when the group changes.

3. Use the same engine the app uses, such as `find::search`, so the story shows what the app would show.

4. Run it:

   ```bash
   cargo run --features storybook --bin storybook
   cargo test --workspace --all-features --locked
   ```

   The test `every_story_paints_a_few_frames` builds every registered story and paints it headless with `run_story` for a few frames. A story that panics fails `cargo test`. Picking a story in the browser builds it fresh.

## Not done yet

The other panes (tabs, sidebar, Explain, call path, notes, text view) still read `ReviewApp` directly and have no stories. Each would follow the same steps: a model built by its state, a report back, actions from the host, and an engine with no egui in it.
