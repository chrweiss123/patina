# Plugins

Plugins add palette commands, hosts for quick connect, snippets and a short
hint in the header; with your approval they can also fetch data from servers
you allow and share data with other plugins (see below). A plugin is a `.patina-plugin` file (a tar archive with
`manifest.toml`, `plugin.wasm` and optionally a minisign signature). It is
installed into `~/.local/share/patina/plugins/<name>/` and asks for rights,
which you grant one by one and can take back at any time:

| Right | What it allows |
|---|---|
| `palette` | commands in the command palette |
| `status` | a short hint in the header |
| `hosts` | hosts for quick connect |
| `snippets` | snippets (they never press Enter by themselves) |
| `screen.read` | read the active pane's screen when you run one of its commands |
| `pane.send` | type text into the active or the next pane |
| `network` | HTTPS requests to the servers you approved (API 2) |
| `channel.publish` | publish small data for other plugins in its own channels (API 2) |
| `channel.read` | read the channels of other plugins you approved (API 2) |
| `rule.events` | receive the events of your [rules](rules.md) that name the plugin (API 2) |
| `rule.suggest` | suggest rules, which you accept one by one (API 2) |

A plugin with `screen.read` and `pane.send`, or with `screen.read` and
`network`, is marked as **powerful** everywhere. Text a plugin types into a
live pane, or into several panes (broadcast), always needs your confirmation
first; the question shows the whole text and whether Enter is pressed after it.
A plugin can send at most 4 KiB without control characters, five times in 10
seconds. `files` and `programs` are known but refused in this version.

**Network.** A plugin of API 2 lists the servers it may contact in its
manifest (DNS names, at most 8); you approve each one separately, and none is
approved until you switch it on (an update signed with the same key keeps the
servers you approved; an unsigned one or one with another key starts with all off).
The plugin itself still has no network: it answers with the requests it wants,
Patina checks each one (HTTPS to an approved server only, GET or POST, a few
allowed headers, no cookies), makes it in the background and calls the plugin
again with the responses. Certificates are checked against the system's CA
bundle, redirects are never followed, responses are limited to 64 KiB of text,
and a plugin makes at most 10 requests a minute. Every request is logged with
server, status and size, never its content. A plugin with a `refresh_interval`
is called on its own every 30 seconds to 24 hours (for example to fetch a
status). Revoking a server, switching the plugin off or removing it ends its
running exchanges: no further request is made, and nothing that comes back
afterwards (the response to a request already on its way, or the plugin's
answer) is used.

**Tokens.** A plugin that needs an API token says so in its manifest
(`[secret]`: a label, the header and the servers it is meant for). You type the
token in the plugin's details; Patina keeps it only in the system keyring
(Secret Service, such as GNOME Keyring or KWallet), never in a file. The plugin
never sees it: Patina adds it to requests to those servers only (and only to
servers you approved), and replaces it with `•••` wherever a response repeats
it. Without a keyring nothing can be stored and the plugin runs without the
token. A locked keyring asks to be unlocked only when you act (saving or removing
the token, removing the plugin, "Unlock"), never for a request in the background.
Removing the plugin removes its token (Patina tells you if it could not). The
saved token stays with an update only if the update is signed with the same key
and sends the token the same way (header, prefix) to the same servers; the review
says so. Any other install (an unsigned file, another key, a changed `[secret]`)
removes it first (if the keyring cannot remove it, nothing is installed), and you
enter a new one.

**Channels.** A plugin of API 2 can share small data with other plugins: one
that declares channels in its manifest (`[[channel]]`, at most 4) publishes
JSON values there (at most 16 KiB each, one per channel in 10 seconds), always
under its own name (`<plugin>.<channel>`). Another plugin lists the channels it
reads (`reads`), and you approve each one in the review or in its details; they
start switched on, since reading shares nothing with the outside, and an update
keeps the ones you switched off. Channels live in memory only and go when their
plugin stops. Only the answers of background calls (status and refresh) may
publish, never a command, so what a pane shows cannot flow into a channel.
Publishing is logged with the size, reading with the number of new values,
never the data. Reading adds no way out: what a plugin can do with the data
is still limited by its other rights.

Plugins run as WebAssembly in a sandbox (Wasmtime): no system interface at all
(no WASI, no imports: no files, no network, no programs), a fresh instance per
call, a memory limit (32 MiB), a CPU budget per call and a time limit (a call
is stopped after 2 seconds). A plugin that keeps failing is stopped. Patina uses Wasmtime directly rather than a
plugin framework such as Extism: plugins exchange plain JSON through two
exported functions, so no host functions are needed at all. Every plugin action is logged (time, plugin,
right, pane; never the text) in `plugins.log` in the state folder.

* `patina --no-plugins` (or `PATINA_NO_PLUGINS=1`) starts a separate Patina
  without any plugin (safe mode).
* `patina --check-plugin file.patina-plugin` checks a plugin file (format,
  manifest, signature, module) and calls it once, without installing it. The
  requests it asks for are checked against its servers but never sent, and no
  token is read.
* `[plugins] enabled = false` switches all plugins off.

Unsigned plugins get a strong warning; a signed plugin's key is remembered at
the first install, and a later version signed with another key is called out.
The signatures of manifest and module are bound to each other, so parts of
different versions cannot be combined.

## Installing and managing plugins

Settings → **Plugins**:

* **Install from file**: enter the path of a `.patina-plugin` file and press
  "Load" (on X11 you can also drop the file on the window). Nothing is
  installed yet: a review shows the title, author, version, the signature and
  each right with a switch. `screen.read`, `pane.send` and `rule.events` start switched off,
  and so does each server the plugin may contact; the channels of other
  plugins it reads start switched on.
  A plugin that is not signed, or whose signing key changed, can only be
  installed after ticking "I trust this plugin" (or "I trust the new key").
* **Installed plugins**: each with its version, state (running, off, failed,
  suspended) and an on/off switch; "Unsigned" and "Powerful plugin" are marked.
  Select one to change its rights, servers and channels, set, change or remove its token,
  see its key and folder, or remove it (its key stays remembered).
* **Activity**: the newest entries of the action log (time, plugin, right,
  pane, result, and server, status and size of network requests and whether
  the token went along; never any content), with "Clear".

## Writing plugins

[examples/plugins](../examples/plugins/README.md) has four example plugins (a host
source that also suggests a rule; a palette command that sends the selection to the next pane; and, for
plugin API 2, `alarm-feed`, which fetches open alarms from a server with an API
token and publishes them in a channel, and `alarm-hint`, which reads that
channel and shows a hint in the header), a small Rust SDK and `pack.sh`. In
short:

```sh
cd examples/plugins
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
./pack.sh hosts-list target/wasm32-unknown-unknown/release/hosts_list.wasm hosts-list.patina-plugin
patina --check-plugin hosts-list.patina-plugin
```

Pass a minisign key pair to `pack.sh` to sign the plugin. The README there
describes the manifest, the JSON calls (including requests, tokens, channels,
rule events and rule suggestions) and the module interface (any language that compiles to WebAssembly
without imports works). The full guide for plugin authors is the
[plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/).
