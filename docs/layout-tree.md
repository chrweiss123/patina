# The layout tree (3.0)

How Patina 3.0 keeps the arrangement of its panes, in one page. The data types are in the crate
`patina-layout`; the contract with the rest of the app is [Architecture of 3.0](architecture-3.md).

## The words

- **Window**: holds the tab pages and two docks.
- **Page**: one tab. It holds a tree, the focused pane and, if set, the zoomed pane.
- **Pane** (a *leaf* of the tree): has an id, a kind (`terminal`, `preview`, a plugin's pane) and a
  state that only its kind understands.
- **Split**: two or more parts side by side or on top of each other. Each part has a weight; the
  weights are shares of the whole (they always add up to 1) and none falls below 5 %, so no pane
  vanishes. Closing a pane gives its share to the part before it.
- **Stack**: several items in the same area, one shown, like tabs inside a pane area. Drop a pane
  *into* another to make one.
- **Dock**: a bar at the left or right edge with stacked views (one shown). A view can leave the
  dock and become a pane, and the other way round.
- **Zoom**: one pane shown alone, as large as the page. The tree stays as it is.

## What you can do

Split, close, move a pane next to another (or into it), swap two panes, drag a divider, equalize
all shares, zoom, move the focus to the neighbour in a direction, dock and undock views, open,
close and reorder pages. A change that is not possible is refused with a reason and changes
nothing: a pane cannot be moved onto itself, the last pane of the last page cannot be closed, and
a tree stays within its limits.

## What is saved

Sessions and saved layouts are one JSON text, `{"format": 1, ...}`: a window, or one page for a
layout of a single tab. It holds the tree with weights, the pane ids, kinds and states, the focus,
the zoom, the docks and two counters, so that a pane id is not used again after a restart.
It holds no screen contents and no secrets.

A saved file is not trusted. It is read strictly: pane ids, page ids and docked views must be
unique, ids valid, weights finite and positive, every index inside its list, focus and zoom on
their page. Limits: 4096 nodes, 32 levels deep, 256 pages, 64 KiB of state per pane (4 MiB in
all), 8 MiB of text. A file that breaks a rule is refused as a whole, never half read, and
never crashes Patina. Only the weights are put right on load (the minimum share).
