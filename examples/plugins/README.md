# Patina plugins: examples and SDK

Patina plugins are small WebAssembly modules. They run in a sandbox without
any system interface (no files, no network, no programs, no clock) and can only
do what the user allows, one right at a time. This folder is a Cargo workspace
of its own (not part of Patina's build):

| Folder            | What it is |
|-------------------|------------|
| `sdk/`            | `patina-plugin-sdk`: the request and answer types and the `patina_plugin!` macro |
| `hosts-list/`     | a host source: three hosts for quick connect (right `hosts`) |
| `send-selection/` | a palette command that types the selection into the next pane (rights `palette`, `screen.read`, `pane.send`, `status`; a *powerful* plugin) |
| `pack.sh`         | packs (and optionally signs) a plugin into a `.patina-plugin` file |

## Build

```sh
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
cargo test                      # the handlers, natively
```

The modules are in `target/wasm32-unknown-unknown/release/` (`hosts_list.wasm`,
`send_selection.wasm`). The release profile keeps them small (`opt-level = "s"`,
LTO, `panic = "abort"`, stripped).

## Pack, sign, check

```sh
./pack.sh hosts-list target/wasm32-unknown-unknown/release/hosts_list.wasm hosts-list.patina-plugin
```

To sign, create a key pair once with [minisign](https://jedisct1.github.io/minisign/)
and pass both files:

```sh
minisign -G -p plugins.pub -s plugins.key
./pack.sh hosts-list target/wasm32-unknown-unknown/release/hosts_list.wasm \
    hosts-list.patina-plugin plugins.key plugins.pub
```

Patina shows the key at the first install and remembers it for that plugin; a
later version signed with another key, or an unsigned one, gets a clear warning
and needs the user's explicit confirmation (also after the signed plugin was
removed: the key stays remembered). Keep the secret key safe. With a password
on the key, minisign asks for it twice (manifest and module).

Check a file the way an install would (format, manifest, signature, module) and
call it once per call it offers, without installing anything:

```sh
patina --check-plugin hosts-list.patina-plugin
```

## Install

Settings → Plugins → "Install from file": enter the path and press "Load" (on
X11 you can also drop the file on the window). The review shows the title,
author, version, signature and every right with a switch; nothing is installed
before you press "Install". Plugins live in
`~/.local/share/patina/plugins/<name>/`.

## The plugin file

A `.patina-plugin` file is a plain `ustar` archive with exactly these members
(no folders, no other files):

| Member                  | |
|-------------------------|---|
| `manifest.toml`         | required |
| `plugin.wasm`           | required, a WebAssembly core module (at most 4 MiB) |
| `minisign.pub`          | optional; then also the two signatures below |
| `manifest.toml.minisig` | `minisign -S -m manifest.toml` |
| `plugin.wasm.minisig`   | `minisign -S -m plugin.wasm -t "patina-plugin manifest <line>"` |

The module's signature binds it to this manifest: its trusted comment must be
`patina-plugin manifest ` followed by the second line of
`manifest.toml.minisig` (the signature itself). A manifest and a module signed
for different versions or plugins therefore do not verify together, even with
the same key. `pack.sh` does all of this.

The whole file may be 8 MiB at most.

### manifest.toml

```toml
api = 1                                   # plugin API version
name = "send-selection"                   # [a-z0-9][a-z0-9-]{0,39}: id and folder name
version = "0.1.0"
title = "Send selection"                  # optional (default: name), at most 60 characters
title_de = "Auswahl senden"               # optional
author = "Jane Doe"
description = "Types the selection into the next pane."   # at most 200 characters
description_de = "…"                      # optional
rights = ["palette", "screen.read", "pane.send", "status"]
status_interval = 0                       # optional: 0, or a status call every 5 to 3600 s

[[command]]                               # at most 16; needs the right "palette"
id = "send-selection"
title = "Send selection to the next pane"
title_de = "Auswahl an das nächste Pane senden"
```

Unknown keys are an error. Texts are one line without control or invisible
characters.

## Rights

| Right         | What the plugin gets |
|---------------|----------------------|
| `palette`     | its `[[command]]`s in the command palette (always shown with the plugin's name) |
| `status`      | a short hint in the header (at most one per second, 80 characters, 1 to 300 s) |
| `hosts`       | a host source for quick connect (at most 1000 hosts) |
| `snippets`    | snippets in the palette (at most 50; they never press Enter) |
| `screen.read` | in command calls only: the visible text and the selection of the active pane (64 KiB each), whether it is live and its host |
| `pane.send`   | type text into the active or the next pane (at most 4 actions per call, 5 sends per 10 s) |

`network`, `files` and `programs` may appear in a manifest but are always
refused in this version. `screen.read` and `pane.send` start switched off at
install; with both on the plugin is marked **powerful** everywhere. Text sent
to a live pane, or to several panes (broadcast), always waits for the user's
confirmation. Every action is written to the action log (time, plugin, right,
pane and result; never any content).

## The calls (JSON, API version 1)

Patina sends one request and reads one answer:

```json
{"api":1,"call":"command","command":"send-selection","lang":"en",
 "pane":{"live":false,"host":null},"screen":"…","selection":"ls -l"}
```

`call` is `command`, `hosts`, `snippets` (once after loading) or `status`;
`lang` is `en` or `de`. `pane`, `screen` and `selection` are only there in
command calls of a plugin with `screen.read`. Answers (unknown fields are
ignored):

```json
{"hosts":[{"name":"web-1.example.org","user":"ops","connect":"ssh"}]}
{"snippets":[{"name":"Uptime","description":"…","text":"uptime","hosts":["web-1.example.org"]}]}
{"actions":[{"send":{"to":"next","text":"ls -l"}},{"status":{"text":"Done","secs":5}}]}
{"error":"what went wrong"}
```

`to` is `active` (the pane active when the command started) or `next` (the
next pane of that tab). Text to send must not be empty, at most 4096 bytes,
without control characters except line break and tab (`patina_plugin_sdk::sendable` cleans
it). An answer with an unknown action, or a `send` in the answer to a `status`
call, is refused as a whole; hosts and snippets that break the rules are left
out.

## The module (ABI)

The module may not import anything (no WASI, no host functions) and exports:

* `memory`
* `patina_alloc(len: i32) -> i32`: memory for the request (0 if not possible)
* `patina_call(ptr: i32, len: i32) -> i64`: handles the request at `ptr` and
  returns where the answer lies: `(address << 32) | length`

Every call gets a fresh instance, so memory never has to be freed and nothing
carries over from one call to the next. Limits per call: 32 MiB of memory, a
fuel budget of 500 million (roughly a second of work), a time limit of 2
seconds (a call over it is stopped and counts as a failure), an answer of at
most 256 KiB. A plugin that fails three times in a row
is stopped until it is switched on again. The SDK's `patina_plugin!(handler)`
writes both functions for a `fn(&Request) -> Response`.

## License

The SDK and the example plugins in this folder are licensed under either of
the MIT license (`LICENSE-MIT`) or the Apache License, Version 2.0
(`LICENSE-APACHE`), at your option (`MIT OR Apache-2.0`). A plugin built with
the SDK can therefore use any licence, including a proprietary one. Patina
itself stays under GPL-3.0-or-later; a plugin only talks to it through the
documented JSON interface.
