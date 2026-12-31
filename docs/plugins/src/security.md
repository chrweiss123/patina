# Security

What Patina enforces, so you know what you can rely on and what a user can rely on.

## The sandbox

- A component has **no WASI**: no clock, files, sockets or random numbers. A component that
  imports anything outside [`wit/patina-plugin.wit`](interface.md) is refused. A Lua script sees
  only `string`, `table`, `math`, `utf8` and the table `patina` ([Lua plugins](lua.md)); no
  bytecode is ever loaded.
- Every call runs in a **fresh instance** with its own fuel, memory and time budget
  ([limits](limits.md)). Nothing lives on between calls except what the plugin keeps in its store.
- A trap, an exhausted budget or a refused answer ends the call, never the app.

## Rights

- Each host function and dock point needs a [right](rights.md). The user grants each right at
  install; a right not asked for in `plugin.toml` is never granted, and an update cannot widen
  what the user decided without asking again.
- Every call is checked again when it happens. A right the user took back, or a policy denies,
  is refused at once.
- The system policy always wins over a user's answer where it is stricter.

## What Patina checks in an answer

- A UI tree is checked before it is drawn: one parent per node, no cycles, node, depth and size
  limits, icons from a fixed list, colours only as token names, never RGB.
- Marks use patterns of a linear-time matcher (no back-references, no look-around), with a size
  limit, so a pattern cannot slow the terminal down.
- A hover card or a menu entry **runs no code**: a button names a command, and the command goes
  through the rights check of whoever runs it.
- What the plugin registers in `init` must be what `plugin.toml` declared.

## Network and secrets

- `net.fetch` reaches only the targets of `[net]` that the user approved for this plugin, over
  https. A request that names a secret gets its value added by Patina; the value never reaches
  the plugin. A plugin can ask only whether a secret exists, never read it.
- The settings page of a plugin (7.1: coloured choices, a button, rows) is drawn by Patina from
  `plugin.toml` and text; a colour is a name of a design token, a button runs only a command of
  the plugin through the usual checks, and rows are bounded plain text. The plugin draws
  nothing in the settings window.
- An address the user types (`net_target`, 7.1) is a target only inside the schema of
  `plugin.toml`, only the user can set it (the plugin cannot), the change waits for Apply, and
  private or local addresses are refused unless the schema says so.

## Packages

- A package is a plain archive with a hash list and a hybrid signature (Ed25519 and ML-DSA-87;
  both must verify). Patina remembers the signer of a plugin and refuses a changed key or a
  missing signature unless the user accepts it explicitly. Every start verifies the installed
  files again. See [the package](package.md).
- A repository's list is signed too and pinned by fingerprint; an older list than the last
  accepted one and a package that differs from its entry are refused ([repositories](repository.md)).

## For authors

- Ask only for what you use; `plugin.toml` refuses a dock, network or settings right that it declares nothing for. Give each right an
  honest `why`.
- Treat everything from a pane, a server or an event as untrusted text: show it, never run it.
- Keep secrets in Patina's secret store and name them in requests; never put one in a setting
  that is not marked `secret`.
- Sign your packages and publish the fingerprint of your key on a second channel.
