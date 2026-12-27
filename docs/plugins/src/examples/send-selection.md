# send-selection: a palette command

`send-selection` adds the palette command **Send selection to the next pane**: it types the
selected text into the next pane of the tab, or back into the active pane, as its settings field
says. It never presses Enter.

**Shows:** a `[[command]]`, `screen.read` and `pane.send`, `sendable()`, a notice, a choice
field.
**Rights:** `palette`, `screen.read`, `pane.send`. Reading the screen and typing make it a
**powerful** plugin: Patina marks it everywhere, and both rights start off.

## The manifest

```toml
{{#include ../../../../examples/plugins/send-selection/manifest.toml}}
```

- `api = 3` for the notice; without it the plugin would need the right `status` for a hint.
- One command with the id `send-selection`.
- One settings field `target`, a choice of `next` and `active` with labels in English and German.
  The settings page shows it as a segmented control.

## Walk-through

**Only the user starts it.** The plugin reads the selection only in a `command` call, and Patina
only puts it into that request when the plugin has `screen.read`. Without the right, or without
a selection, `request.selection()` is `None`, and the plugin says so in a notice instead of
guessing (a notice needs no right; an error answer would be wrong, since nothing went wrong):

```rust
let Some(text) = request.selection().and_then(sendable) else {
    return Response::notice(Notice::new("Nothing selected", Level::Info).secs(5));
};
```

**Clean before sending.** `sendable()` keeps line breaks and tabs, drops every other control
character and the characters that hide or reorder text, and cuts to 4 KiB. Patina would refuse a
send with any of them.

**The settings choose the pane.** `request.setting_text("target")` is `"next"` or `"active"`
(Patina only saves one of the options); anything else falls back to the next pane.

**Never Enter.** The action has `enter: false`: the user sees the text in the pane and decides.

**Patina's questions stay.** A live pane, or a tab in broadcast mode, asks the user before
anything is typed. The plugin does not try to avoid that.

**The tests** cover the cleaned text, the missing selection (in German, too), an unknown command
and the settings field.

## The whole source

```rust
{{#include ../../../../examples/plugins/send-selection/src/lib.rs}}
```
