# The interface

The interface is the WIT package `patina:plugin@7.1.0` ([what is new](api-71.md); components of 7.0 still load):
[`wit/patina-plugin.wit`](https://github.com/chrweiss123/patina/blob/main/wit/patina-plugin.wit)
in Patina's repository. A plugin is a component of its world `plugin`; a Lua script implements
the same functions ([Lua plugins](lua.md)).

## What a plugin exports

| Export | Called when |
|---|---|
| `init` | once after loading; the plugin registers what it adds with `docks.register` |
| `on-event` | an [event](dock-data.md) it subscribed to, or one of its timers |
| `on-command` | one of its [commands](dock-commands.md) runs |
| `on-ui` | the user clicks, types, toggles or removes something in one of its trees |
| `view` | Patina needs the [tree](ui-tree.md) of a sidebar view or a bar item |
| `pane` | Patina needs the tree of a pane of one of its [pane types](dock-pane.md) |
| `marks`, `hover` | the [marks](dock-marks.md) on a text, the card over a mark |
| `settings-changed` | one of its [settings](dock-settings.md) changed |

Each returns `result<_, error>` (or a value). Every call gets a fresh instance: keep nothing in
memory between calls, use the [store](host.md#store).

## What a plugin imports

One interface per family of [rights](rights.md): `log`, `net`, `store`, `secrets`, `panes`,
`commands`, `events`, `toast`, `clipboard`, `settings`, `timer`, `docks`, `env` and `files`. They are described
in [Host functions](host.md). A component that imports an interface whose right it did not ask
for, or the user did not grant, does not load. There is no WASI: a component that imports
anything outside this file is refused.

## Errors

A host function returns `error` with a `code` and a `message`:

| Code | Meaning |
|---|---|
| `denied` | the right is missing or denied by policy |
| `needs-approval` | the user has to approve the right first; try again later |
| `not-found` | there is no such pane, key, target |
| `invalid` | the arguments are wrong |
| `too-large` | over a [limit](limits.md) |
| `unavailable` | not possible now: offline, not during `init`, no such pane |
| `failed` | anything else |

An export that returns an `error` ends its call; the app goes on. Messages are for logs, not for
users.

## Answers

What `view`, `pane` and `on-ui` return is a `tree-change`: the whole [tree](ui-tree.md), a list of
patches (`update`) or `unchanged`. What `marks` and `hover` return is a list of marks and a card.
Patina checks each answer before it uses it, and refuses one that is too large or malformed.
