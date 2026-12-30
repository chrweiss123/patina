# Limits

All the numbers in one place. Patina checks every one of them on its side; the SDK has most of
them in [`patina_plugin_sdk::limits`](api/patina_plugin_sdk/limits/index.html), so a plugin can
stay within them.

Limits are there against a broken plugin that would hang Patina or fill memory or disk, never
to keep a plugin small. API 3 raises the ones real plugins run into; a plugin of API 1 or 2
keeps the limits it always had.

## The module and a call

| What | API 1 and 2 | API 3 |
|---|---|---|
| plugin file (`.patina-plugin`) | 32 MiB | 32 MiB |
| module (`plugin.wasm`) | 16 MiB | 16 MiB |
| manifest | 64 KiB | 64 KiB |
| imports of the module | none | the five store functions of module `patina` |
| memory per call | 128 MiB | 128 MiB, plus six times the request beyond 256 KiB, at most 1 GiB |
| fuel per call | 2 billion (the time limit ends a call first) | 2 billion, plus 64 per byte of request beyond 256 KiB |
| time per call | 2 seconds | 2 seconds, plus 0.1 seconds per 512 KiB of request beyond 256 KiB |
| request | 256 KiB (largest channels left out first) | 256 KiB; a `fetched` request as large as its responses (up to 2 × 64 MiB), a `file` call as large as the opened file (up to 64 MiB, as base64 or escaped text) needs |
| answer | 256 KiB | 16 MiB |
| failures in a row before the plugin is suspended | 3 | 3 |
| installed plugins | 128 | 128 |

## The manifest

| What | Limit |
|---|---|
| `name`, command `id`, channel and setting `key` | `[a-z0-9][a-z0-9-]{0,39}` |
| `version` | 20 characters |
| `title`, command `title` | 60 characters |
| `author` | 80 characters |
| `description` | 200 characters |
| commands | 16 |
| `status_interval` | 0, or 5 to 3600 seconds |
| `refresh_interval` | 0, or 30 to 86400 seconds |
| `timer_min_interval` (API 3) | 1 to 31536000 seconds (default 1) |
| servers in `[network]` | 8 |
| `max_response_mib` (API 3) | 1 to 64 (default 16) |
| `timeout` / `connect_timeout` (API 3) | 1 to 300 seconds (default 60 / 10) |
| `[secret]` label / prefix | 40 characters / 32 bytes |
| channels | 4 (description 120 characters) |
| `reads` | 4 |
| settings fields | 16, of them 3 secret |
| setting label / description | 60 / 200 characters |
| text field `max_length` | 1 to 512 (default 200) |
| list field `max_items` / entry length | 1 to 64 (default 16) / 1 to 256 (default 100) |
| choice options | 2 to 16 |
| setting `pattern` | 200 characters |
| all setting values as JSON | 16 KiB |
| sidebars, `[[panel]]` (API 3) | 8 |

## Answers

| What | API 1 and 2 | API 3 |
|---|---|---|
| actions per answer | 4 | 64 |
| text of a send | 4096 bytes | 4096 bytes |
| sends | 5 per 10 seconds | 5 per 10 seconds |
| status hint | 80 characters, 1 to 300 seconds, one per second | the same |
| hosts | 1000 | 1000 (subtitle 160, badge 24 characters) |
| snippets | 50 | 50 |
| rule suggestions | 8 | 8 |
| screen and selection in a command | 64 KiB each | 64 KiB each |

## Network

| What | API 2 | API 3 |
|---|---|---|
| requests per answer | 2 | 2 |
| rounds of requests per call | 2 | 2 |
| requests per minute per plugin (refused ones count) | 10 | 120 |
| path and query of a URL | 2048 bytes | 2048 bytes |
| headers per request | 8 | 8 |
| body of a POST | 16 KiB | 16 KiB |
| response body the plugin gets | 64 KiB | 16 MiB; 1 to 64 MiB with `max_response_mib` |
| gzip | no | asked for and unpacked (the limit holds after unpacking) |
| `state` | 8 KiB | 8 KiB |
| connect / request | 5 / 15 seconds | 10 / 60 seconds; 1 to 300 each in the manifest or per request |
| whole call with its requests | 30 seconds | 10 minutes |

Details: [Network](network.md) and [Network in API 3](network-v3.md).

## Channels and rules (API 2)

| What | Limit |
|---|---|
| value of a channel | 16 KiB of JSON |
| publishes per channel | one in 10 seconds |
| rule events | one at a time, 10 a minute |

## Timers (API 3)

| What | Limit |
|---|---|
| timers per plugin | 32 |
| interval | 1 second (or `timer_min_interval`) to a year |
| timer calls | one at a time per plugin |

## Storage (API 3)

| What | Limit |
|---|---|
| the whole store | 16 MiB: keys + values + 32 bytes per entry (a system policy may lower it) |
| a key | 1 to 1024 bytes |
| a value | UTF-8 text, as large as the store allows |

## Notices, header element, desktop notifications (API 3)

| What | Limit |
|---|---|
| notice | 200 characters, 1 to 120 seconds (default 6), 10 a minute; button label 24 characters |
| header element | 120 characters (48 shown), tooltip 300, 1 to 86400 seconds or until changed, two changes a second |
| desktop notification | title 60, body 200 characters, 10 a minute |

## Sidebars and forms (API 3)

| What | Limit |
|---|---|
| sidebars per plugin (`[[panel]]`) | 8 |
| answer of a `panel` call | 16 MiB |
| rows in all tables of a sidebar | 100,000 |
| other elements | 10,000 |
| nesting of rows and sections | 16 levels |
| columns of a table | 32 |
| a text | 8,192 characters |
| row key / id | 512 / 64 bytes |
| actions of a table / of an answer | 32 / 8 |
| properties of a detail or property list | 200 |
| fields of a form | 500 |
| nesting of lists in a form | 4 levels |
| entries of a list / of all lists | 5,000 / 50,000 |
| options of a select | 1,000 |
| form label / value | 1,000 / 65,536 characters |

## Layout (API 5)

| What | Limit |
|---|---|
| answer of a `panel` call | 16 MiB |
| nodes of a tree (list item nodes and spans included) | 100,000 |
| list items of a tree (all lists together) | 100,000 |
| nesting | 24 levels |
| a text, label or value | 8,192 characters |
| spans of a text | 64 |
| options of a select or multi / of a segment | 1,000 / 2 to 12 |
| operations of an update | 1,000 |
| grid columns | 1 to 12 |
| sizes / spacing and padding | 0 to 4,096 / 0 to 64 pixels |
| id / list key | 64 / 512 bytes |
| tables and forms in a tree | the limits above for sidebars and forms |
| weight of a tree, also after updates | 16 MiB: texts, ids and keys in bytes, plus 64 bytes per part of a table or form |

More in [Layout](layout.md#limits).

## IOC lookups (API 6)

| What | Limit |
|---|---|
| values of an `enrich` call | 1 to 50 (only those the user ticked) |
| a value | 2,048 bytes |
| items of the answer | at most as many as values sent |
| text of an item | one line, shown cut to 120 characters |

## Files (API 3)

| What | Limit |
|---|---|
| a file to open | 64 MiB |
| a file to save | what fits in the 16 MiB answer (about 16 MiB of text, 12 MiB as base64) |
| `state` | 64 KiB |
| extensions of an open dialog | 32 |
| dialogs | one per window at a time |

## Repositories (Patina 0.12)

| What | Limit |
|---|---|
| `index.json` | 1 MiB, 500 entries |
| `index.json.minisig`, `minisign.pub` | 4 KiB each |
| plugin file | 32 MiB |
| repository name / address | 60 / 200 characters |
| repositories a user adds | 16 |
