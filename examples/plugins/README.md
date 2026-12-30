# Patina plugins: examples and SDK

Patina plugins are small WebAssembly modules. They run in a sandbox without
any system interface (no files, no network, no programs) and can only do what
the user allows with the rights confirmed at install. A plugin of API 2 can
still use HTTPS: it asks Patina for the requests, and Patina makes them for it,
to the servers the user approved. API 3 (Patina 2.0) adds timers, the
clock, a key-value store, notices, a header element, desktop notifications,
sidebars with forms and files through Patina's dialog. The full reference is
the plugin book (see [Reference](#reference) below). This folder is a Cargo
workspace of its own (not part of Patina's build):

| Folder            | What it is |
|-------------------|------------|
| `sdk/`            | `patina-plugin-sdk` 0.9: the request and answer types (API 1 to 6: settings fields, the pane's Git repository, timers, the store, notices, header element, sidebars, forms, files; API 4: menu entries, host cards, pane badges, header bar entries, the building blocks; API 5: the layout builder of free sidebars and their updates; API 6: IOC lookups) and the `patina_plugin!` macro |
| `hosts-list/`     | a host source: three hosts for quick connect with subtitles and a badge, and a suggested rule for them (API 3; rights `hosts`, `rule.suggest`) |
| `send-selection/` | a palette command that types the selection into the next pane, or the active one as its settings field says; a notice when nothing is selected (API 3; rights `palette`, `screen.read`, `pane.send`; a *powerful* plugin) |
| `alarm-feed/`     | fetches the open alarms from a server on its own timer with an API token and publishes them in a channel; remembers the alarms it has seen in its store and announces new ones with a notice and a desktop notification; settings fields for the path, the severity, the hosts and the interval (API 3; rights `network`, `channel.publish`, `notify`) |
| `alarm-hint/`     | reads that channel: its own header element coloured by the worst alarm, and the hosts with alarms in quick connect with a badge; settings fields for when it shows (API 3; rights `channel.read`, `status`, `hosts`) |
| `github/`         | the pull request and CI status of the focused pane's branch from api.github.com in its own header element, with an optional token (API 3; rights `status`, `palette`, `network`, `pane.git`) |
| `alarm-list/`     | a template for real plugins of API 5: the open alarms of a server in a layout sidebar (tiles, a search field, filter chips, a keyed list whose items unfold in place, updates of only what changed), a filter editor, a poll timer, the store, a header element with counters, notices, export and import, a header bar entry, a card and a menu entry on host names (rights `network`, `panel`, `status`, `palette`, `status.bar`, `hover.host`, `menu.host`; see its README) |
| `pack.sh`         | packs (and optionally signs) a plugin into a `.patina-plugin` file |

## Build

```sh
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
cargo test                      # the handlers, natively
```

The modules are in `target/wasm32-unknown-unknown/release/` (`hosts_list.wasm`,
`send_selection.wasm`, `alarm_feed.wasm`, `alarm_hint.wasm`, `github.wasm`, `alarm_list.wasm`). The release profile keeps them small (`opt-level = "s"`,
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

The check never sends a request: it reports the requests a plugin asks for
(and refuses the ones Patina would refuse), then calls it again as if every
request had failed. It reads no token.

## Install

Settings → Plugins → "Install from file": enter the path and press "Load" (on
X11 you can also drop the file on the window). The review shows the title,
author, version, signature and every right with a switch, each server the
plugin may contact and each channel of another plugin it reads, all ticked:
untick what it should not get; nothing is installed before you press
"Install" ([Rights](../../docs/plugins/src/rights.md)). A plugin that
needs a token gets it in its details afterwards. Plugins live in
`~/.local/share/patina/plugins/<name>/`.

## Reference

The plugin book (`docs/plugins`, built with mdbook) is the reference; this
README does not repeat it:

- [How plugins work](../../docs/plugins/src/concept.md) and
  [your first plugin](../../docs/plugins/src/tutorial.md)
- [The manifest](../../docs/plugins/src/manifest.md),
  [rights](../../docs/plugins/src/rights.md),
  [calls and answers](../../docs/plugins/src/calls.md)
- [Network](../../docs/plugins/src/network.md) (API 3:
  [network in API 3](../../docs/plugins/src/network-v3.md)),
  [secrets](../../docs/plugins/src/secrets.md),
  [settings fields](../../docs/plugins/src/settings.md),
  [data channels](../../docs/plugins/src/channels.md),
  [rules](../../docs/plugins/src/rules.md)
- API 3: [migration](../../docs/plugins/src/migration-v3.md),
  [timers](../../docs/plugins/src/timers.md),
  [storage](../../docs/plugins/src/storage.md),
  [notices and the header element](../../docs/plugins/src/display.md),
  [sidebars](../../docs/plugins/src/panels.md),
  [forms](../../docs/plugins/src/forms.md),
  [files](../../docs/plugins/src/files.md)
- API 4: [migration](../../docs/plugins/src/migration-v4.md),
  [menu entries, host cards, badges and shortcuts](../../docs/plugins/src/extensions.md),
  [building blocks](../../docs/plugins/src/blocks.md)
- API 5: [migration](../../docs/plugins/src/migration-v5.md),
  [layout](../../docs/plugins/src/layout.md)
- [Limits](../../docs/plugins/src/limits.md),
  [the module (ABI, other languages)](../../docs/plugins/src/module.md),
  [signing and the plugin file](../../docs/plugins/src/signing.md),
  [your own repository](../../docs/plugins/src/repository.md)
- [The example plugins, walked through](../../docs/plugins/src/examples/index.md)

## License

The SDK and the example plugins in this folder are licensed under either of
the MIT license (`LICENSE-MIT`) or the Apache License, Version 2.0
(`LICENSE-APACHE`), at your option (`MIT OR Apache-2.0`). A plugin built with
the SDK can therefore use any licence, including a proprietary one. Patina
itself stays under GPL-3.0-or-later; a plugin only talks to it through the
documented JSON interface.
