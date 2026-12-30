# The shell widgets (3.0)

`src/shell/` draws the layout tree of `patina-layout` with iced widgets. It does not know the
app: it takes a `Node` and closures that render a pane, and it answers with `ShellMsg`. The app
applies the message to its `Window` and builds the view again.

| Part | What it is | Messages |
|---|---|---|
| `split` | A `Node::Split`: parts, 4 px dividers, hover, drag, double click | `Resize { path, index, delta }`, `Equalize { path }` |
| `stack` | The tab strip of a `Node::Stack` (pill tabs) and of a dock (underline tabs): close button, reorder, scrolling | `StackSelect`, `StackClose`, `StackReorder`, `DockSelect`, `DockReorder` |
| `dock` | A side dock: view tabs, badge slot, width handle with readout, empty hint | `DockResize { dock, width }`, `DockCollapse`, `DockDragging` |
| `pane_frame` | Header (fields, buttons, "more"), body, footer, focus ring | `HeaderMore { pane }` |
| `drop_overlay` | The five drop zones while a pane or view is dragged | `MovePane`, `ViewToPane` (from `resolve`) |
| `tree` | `node_view`: a whole `Node`, splits nested, stacks, leaves from your closure | – |

How a drag works: a pane header or a tab that leaves its strip sends `DragMove { payload, pos }`.
The app keeps the payload, shows `drop_overlay` over the pane that `drop_overlay::target_at` finds,
and on `DragEnd` calls `drop_overlay::resolve` and applies the result (`Window::move_pane`,
or `Window::view_to_pane` followed by `move_pane` to the target). `DragCancel` ends it.

Resizing: the widget keeps the minimum size of every part (and asks again when the model refuses),
`Window::resize` takes `delta` as a fraction of the whole split. `split::key_resize` makes the same
message for a keyboard command. Colours, spacing and radii come from `patina-tokens` only.

Offscreen pictures of all of it (made-up content, three window sizes):
`PATINA_SCREENS_DIR=<dir> cargo test --bin patina shell:: -- --ignored shots`.

## In the app

A tab is a `patina_layout::Page` (`src/pages.rs`). The window draws it with `tree::node_view`: a
divider drag or a double click arrives as `ShellMsg::Resize` or `Equalize` and changes the weights
of the page (a tmux tab keeps the sizes tmux gave it). A zoomed pane fills the area alone.

`Leaf.kind` says what a pane is. `terminal` is the only kind drawn today. A leaf of another kind
(a module that is off, a plugin that is gone) shows "Pane type not available", keeps its place,
can be focused, zoomed and closed, and is saved again with its kind and state.
