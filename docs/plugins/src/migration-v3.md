# Migration from API 2 to API 3

API 3 (Patina 2.0.0-alpha.4) is made for plugins that do real work: a monitoring or alarm
plugin with answers of a megabyte and more, lists the user filters, editors for those filters,
an export and an import. It is generous: the rights are still confirmed once at install, and
nothing asks again afterwards; the limits only stop a plugin that runs amok.

**You do not have to migrate.** API 1 and API 2 plugins run unchanged, byte for byte: they get
the same requests, their answers are checked by the same rules, and none of the new fields means
anything to them. Move to API 3 when you want one of its features.

## What changes at a glance

| With API 2 | With API 3 | Chapter |
|---|---|---|
| `refresh_interval`: one fixed interval, 30 s at the least | named timers the plugin starts itself, 1 s at the least; a `start` call after loading | [Timers and the clock](timers.md) |
| no clock in the sandbox | `now_ms` and `tz` in every request | [Timers and the clock](timers.md) |
| state between calls only through a channel of its own, or `state` of a fetch | a key-value store of its own, up to 16 MiB, kept across restarts | [Storage](storage.md) |
| responses up to 64 KiB, 15 s per request | 16 MiB (up to 64 MiB), gzip, 60 s per request (1 to 300 s), 10 minutes per call | [Network in API 3](network-v3.md) |
| answers up to 256 KiB, 4 actions | answers up to 16 MiB, 64 actions | [Limits](limits.md) |
| `{"error": …}` to tell the user something | notices (info, warning, error) with an optional button | [Notices](display.md#notices) |
| a status hint shared by all plugins, 80 characters, at most 300 s | a header element of its own: icon, colour, tooltip, a click; stays until changed | [Header element](display.md#header-element) |
| – | desktop notifications (right `notify`) | [Desktop notifications](display.md#desktop-notifications) |
| hosts with a name and a user | hosts with a subtitle and a severity badge | [Host extras](host-extras.md) |
| – | sidebars with tables, details, buttons and forms (right `panel`) | [Sidebars](panels.md), [Forms](forms.md) |
| – | a save and an open dialog for exports and imports | [Files](files.md) |
| a request carries what the plugin needs | the same, plus `timer`, `panel`/`event` or `file` for the new calls | [Calls and answers](calls.md#api-3) |

## Step by step

### 1. The manifest: `api = 3`

```toml
api = 3
```

That is all a manifest needs. Everything an API 2 manifest may hold stays valid. The new keys,
each only with `api = 3` (an older API refuses them):

| Key | What it is |
|---|---|
| `timer_min_interval` | the shortest interval of the plugin's timers, 1 (default) to 31536000 seconds |
| `[network]` `max_response_mib` | the largest response body, 1 to 64 MiB (default 16) |
| `[network]` `timeout`, `connect_timeout` | seconds per request and to connect, 1 to 300 (default 60 and 10) |
| `[[panel]]` with `id`, `title`, `title_de` | a sidebar, at most 8; comes with the right `panel` |
| the rights `notify` and `panel` | desktop notifications; sidebars |

A plugin with `api = 3` needs Patina 2.0.0-alpha.4 or newer; an older Patina refuses the
manifest ("needs a newer Patina"). A [repository](repository.md) entry of an API 3 plugin gets
`min_patina` 2.0.0 (`patina --plugin-tool index` writes it): a pre-release of 2.0.0 counts as
2.0.0 there, so a 2.0.0-alpha.3 or older still offers the plugin and then refuses its manifest
at install.

### 2. The SDK

Use an SDK that speaks API 3 (`patina_plugin_sdk::API` is 3). The SDK answers a request of a
newer API than its own with an error, so an API 3 manifest with an SDK of API 2 does not work.
Nothing else in your code has to change: every type and helper of API 2 stays.

### 3. `refresh` becomes a timer

```rust
// API 2: refresh_interval = 60 in the manifest
Call::Refresh => poll(request),

// API 3: start the timer once loaded, then poll on each tick
Call::Start => Response::empty().timer("poll", 60),
Call::Timer("poll") => poll(request),
```

The `start` call comes after Patina starts, after an install or update and when the plugin is
switched on again; timers end when the plugin stops. `refresh_interval` still works with
API 3, so you can move later. A timer call may do what a refresh call may: ask for requests,
publish, show a hint, a notice or the header element; it never types into a pane. The `fetched`
call after a timer's requests says `"for": "timer"`: keep the timer's name in `state` if you
have several.

### 4. Error answers become notices

With API 2, `{"error": "…"}` was the only way to tell the user something from a command. With
API 3, use a notice for everything that is not a failure of the plugin:

```rust
// API 2
Response::error("No alarms to export")

// API 3
Response::notice(Notice::new("No alarms to export", Level::Info))
```

An `error` answer to a command of an API 3 plugin still reaches the user (as a notice with the
level `error`), and it is still not counted as a failure.

### 5. The status hint becomes the header element

The status hint (`Response::status`) still works. For a lasting display of your own (a count, a
state colour, a tooltip, a click that opens your sidebar) use the header element. It needs the
same right, `status`:

```rust
Response::header(Some(
    Header::new("3 alarms", Tone::Error).icon("bell").click(Click::Panel("alarms".into())),
))
```

`status_interval` and the `status` call stay as they are; with timers you may not need them.

### 6. Larger answers

Ask for the size your server needs in `[network]` (`max_response_mib`, up to 64) and longer
timeouts if it is slow (`timeout`, per request also `Fetch::timeout`). Patina asks for gzip and
unpacks it. A call with a large request gets more memory and time in proportion, so a 16 MiB
answer can be parsed whole; parse into typed structs, not `serde_json::Value`. These keys are
part of the network right: there is no extra question for them.

### 7. The store instead of channels for your own state

If your API 2 plugin published into a channel of its own only to read it back in the next call,
or carried data in `state` from call to call, keep it in the store instead:

```rust
store::set_json("last", &alarms)?;
let last: Vec<Alarm> = store::get_json("last")?.unwrap_or_default();
```

The store needs no right and survives restarts. Channels stay what they are for: data shared
with *other* plugins.

### 8. Sidebars and forms

For lists the user works with, declare a sidebar and ask for the right `panel`:

```toml
rights = ["panel", "palette", "status"]

[[panel]]
id = "alarms"
title = "Alarms"
```

The sidebar's `panel` calls carry the user's events (open, click, select, row action, filter,
form submit); answer with a tree of elements, actions (notices, the header element and desktop
notifications included) and timers as in any other answer. A filter editor is a `form` element in a sidebar,
and the filters go into the store. See [Sidebars](panels.md) and [Forms](forms.md).

### 9. Files

For an export or an import, answer a command (or a sidebar button) with `file.save` or
`file.open`. Patina shows its own dialog, and the plugin gets the outcome in a `file` call. No
right is needed: the user's choice in the dialog is the confirmation. See [Files](files.md).

## What stays as it is

- The sandbox: a WebAssembly module, no WASI, no files, no network, no programs of its own. The
  only imports an API 3 module may have are the five functions of its store
  ([Storage](storage.md#other-languages)); a module of API 1 or 2 with imports is refused.
- The network goes only to the servers of `[network]` that the user approved; HTTPS only, no
  redirects, the token only to its servers.
- Rights are asked for in the manifest and confirmed once, as a list, at install. Every right
  the manifest asks for is ticked in that review; from a [trusted source](repository.md#a-repository-users-trust)
  there is no review at all. The user can switch any right off later.
- `pane.send` from commands only, live panes and broadcasts always ask, channels are never
  filled from commands, three failures in a row suspend the plugin.
- The system policy can still limit everything (`deny_rights` takes `notify` and `panel` too,
  `store_mib` limits the store).

## Checklist

- [ ] `api = 3` in the manifest, and the SDK speaks API 3.
- [ ] `refresh_interval` replaced by a timer started in `start` (or kept on purpose).
- [ ] What the user should read is a notice, not an `error` answer.
- [ ] A lasting status is the header element; the plugin takes it away (`header: null`) when
      there is nothing to show.
- [ ] `[network]` asks only for the response size and timeouts the server needs.
- [ ] Own state is in the store, not in a channel; channels only for other plugins.
- [ ] `notify` and `panel` only if the plugin uses them; every `[[panel]]` has a sidebar that
      answers `open`.
- [ ] Every text the plugin shows still makes sense with presentation mode masking host names.
- [ ] The repository entry needs Patina 2.0.0 (`min_patina`, written by `--plugin-tool index`).
- [ ] `patina --check-plugin your.patina-plugin` is clean.

## `patina --check-plugin`

The check reads an API 3 manifest with all its new keys and prints them (the `network:` line
shows the response limit and the timeouts). It calls the plugin once per call it offers, as
before, and for API 3 also `start`, so timers the answer starts and notices it shows are checked
against the rules. Requests are checked but never sent, sidebars are not opened, and no file
dialog appears.
