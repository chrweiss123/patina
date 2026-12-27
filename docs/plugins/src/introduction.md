# Patina plugins

[Patina](https://github.com/chrweiss123/patina) is a terminal for Linux, built for ssh and
operations work. Plugins add to it what only your team knows: your hosts, your monitoring, your
ticket system, your commands.

This book shows how to write a plugin, test it, sign it and publish it. It is written for
plugin authors. If you only want to *use* plugins, the page Settings → Plugins in Patina and
the [README](https://github.com/chrweiss123/patina#plugins) are enough.

## What a plugin can do

Each of these needs a [right](rights.md); the user confirms the list once, at install:

- add commands to the command palette,
- show a short hint in the header,
- add hosts to quick connect and snippets to the palette,
- read the active pane when the user runs one of its commands, and type text into a pane,
- fetch data over HTTPS from servers the user approved, with an API token from the keyring,
- share data with other plugins in channels,
- take part in the user's rules: get their events, suggest new rules,
- have settings fields that Patina turns into a settings page,
- with API 3: show an element of its own in the header, send desktop notifications and have
  sidebars of its own with tables, details, buttons and forms.

With API 3 a plugin also gets, without a right of its own: timers at the intervals it chooses,
the clock and the time zone, a key-value store that stays across restarts, notices (short
messages with a button), a subtitle and a severity badge for its hosts, and a save and an open
dialog for exports and imports. [Migration from API 2 to API 3](migration-v3.md) has the
overview.

## What a plugin cannot do

A plugin is a WebAssembly module in a sandbox. It has no files, no network, no programs and no
randomness of its own (API 3 gets the time in every request and a store of its own, nothing
more). It never sees a token. It reaches only the servers its manifest names that the user
approved. It cannot type into a live pane, or into several panes at once, without the user's
confirmation. [How plugins work](concept.md) explains the model.

## What you need

- [Rust](https://rustup.rs/) with the target `wasm32-unknown-unknown` (any language that
  compiles to WebAssembly without imports works; Rust has an SDK),
- Patina 0.12 or newer (2.0.0-alpha.4 or newer for API 3),
- [minisign](https://jedisct1.github.io/minisign/) to sign plugins (optional, recommended).

## Versions

This book describes **Patina 2.0** (API 3 from 2.0.0-alpha.4 on), plugin **API 3** and the
Rust SDK **`patina-plugin-sdk` 0.6**. Plugins written for API 1 and API 2 still work,
unchanged; the chapters say what needs API 3. [API versions and
changes](changes.md) lists what came when.

## How this book is organised

| Part | What is in it |
|---|---|
| Getting started | the model and a [tutorial](tutorial.md): a working plugin in 15 minutes |
| Reference | one topic per page: the [manifest](manifest.md), [rights](rights.md), the [calls](calls.md), [network](network.md), [settings fields](settings.md), [limits](limits.md), … |
| API 3 | what API 3 adds: [migration](migration-v3.md), [timers](timers.md), [storage](storage.md), [larger answers](network-v3.md), [notices and the header element](display.md), [host extras](host-extras.md), [sidebars](panels.md), [forms](forms.md), [files](files.md) |
| Shipping | [testing](testing.md), [signing](signing.md), [your own repository](repository.md), the [security checklist](checklist.md) |
| Examples | the [example plugins](examples/index.md), annotated |

The [API reference](api-reference.md) of the Rust SDK is generated from its source and
published with this book.

## Licence

Patina is licensed under GPL-3.0-or-later. The plugin SDK and the example plugins are licensed
under MIT OR Apache-2.0, so a plugin can use any licence, including a proprietary one; it only
talks to Patina through the documented JSON interface. The code examples in this book may be
used under the same terms as the SDK (MIT OR Apache-2.0).
