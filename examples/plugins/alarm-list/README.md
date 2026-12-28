# alarm-list: a template for a real Patina plugin (API 4)

The open alarms of a monitoring server in a Patina sidebar, with a filter editor. Copy this
folder when you write a plugin for your own system: it has the parts a real plugin needs and
keeps each of them small. `alarms.example.com` stands for your server.

## What it shows

| Part | Where |
|---|---|
| a timer that polls the server (`start`, `timer`, interval from a settings field) | `src/lib.rs`: `handle`, `background` |
| one HTTPS request with the API token from the keyring; gzip, up to 32 MiB, 90 s (manifest `[network]`) | `src/lib.rs`: `fetch`; `manifest.toml` |
| parsing a large answer (a megabyte and more) into typed structs | `src/alarms.rs` |
| the key-value store: the last list, the alarms already seen, the filters | `src/lib.rs`: `keep`, `fresh_critical`, `load_*` |
| the header element: coloured counters, colour by the worst alarm, tooltip, click opens the sidebar | `src/view.rs`: `header` |
| an entry in Patina's header bar: when the list was fetched (API 4, right `status.bar`) | `src/view.rs`: `fetch_entry` |
| a card on host names in panes with the host's alarms (API 4, right `hover.host`) | `src/lib.rs`: `handle`; `src/view.rs`: `card` |
| a context menu entry on host names, "Alarms of this host" (API 4, `[[menu]]`, right `menu.host`) | `src/lib.rs`: `host_menu` |
| a notice for new critical alarms, with a button that opens the list | `src/view.rs`: `notice` |
| a sidebar with a tile per severity and a table: columns, sorting, filter field, groups by severity, badges and colours, rows that unfold their details and actions | `src/view.rs`: `list`, `table` |
| row actions: open a pane to the host (`open_host`), put a command into the input line (`input`) | `src/lib.rs`: `row_action` |
| a second sidebar with a form: a list of filter rules with an eye and an invert toggle each, select, text and number fields | `src/filters.rs`: `FilterSet::form`, `from_form` |
| export and import of the filters through Patina's file dialog | `src/lib.rs`: `filters_event`, `file`; `src/filters.rs`: `export`, `import` |

The plugin book walks through it: "Examples → alarm-list" (`docs/plugins/src/examples/alarm-list.md`).

## Adapt it

1. Copy the folder; rename the crate (`Cargo.toml`) and the plugin (`name`, `title`,
   `description` in `manifest.toml`). Outside this workspace, replace the `workspace = true`
   entries in `Cargo.toml` with versions and point `patina-plugin-sdk` at the SDK.
2. Put your server into `[network]` and `[secret]` of the manifest and into `SERVER` in
   `src/lib.rs`. Set `max_response_mib` and `timeout` to what your largest answer needs. No
   token? Remove `[secret]` and the `.secret()` of the request.
3. Change `Wire` and `Alarm` in `src/alarms.rs` to the fields of your server's answer, and
   `Severity` to its levels. serde ignores every field you do not name.
4. Change the columns and the details in `src/view.rs`, and the fields a filter rule can look at
   (`Which`) in `src/filters.rs`.
5. Keep the tests in `src/tests.rs` running: they call the handler with JSON as Patina does, with
   the SDK's store in memory.

`fixtures/alarms.json` is a small answer in the expected format, for your tests and to compare
with your server's.

## Build, pack, install

In `examples/plugins` (or your own copy):

```sh
rustup target add wasm32-unknown-unknown
cargo test -p alarm-list
cargo build --release --target wasm32-unknown-unknown -p alarm-list
patina --plugin-tool pack alarm-list target/wasm32-unknown-unknown/release/alarm_list.wasm \
    alarm-list.patina-plugin                    # add --key/--pub to sign it
patina --check-plugin alarm-list.patina-plugin  # never sends a request
```

Install the file in Settings → Plugins → "Install from file", confirm the rights and the server
once (tick `hover.host` for the cards: it is off by default), then enter the API token in the plugin's details. Open the sidebar from the command
palette ("Alarms", "Alarm filters") or with a click on the header element. In a company, put the
plugin into your own repository and mark it as trusted: updates then install without the rights
dialog.

## Limits worth knowing

- The plugin's answer may be up to 16 MiB; a sidebar of 2,000 alarms is about 0.8 MiB.
- The store holds up to 16 MiB (a system policy may allow less); the cache of a few thousand
  alarms is about a megabyte.
- A sidebar's answer carries only its tree and the sidebar actions (`open_host`, `input`,
  `command`, `open_panel`): header and notices come from the background calls.
