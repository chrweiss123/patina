# Limits

All the numbers in one place. Patina checks every one of them on its side; the SDK has most of
them in [`patina_plugin_sdk::limits`](api/patina_plugin_sdk/limits/index.html), so a plugin can
stay within them.

## The module and a call

| What | Limit |
|---|---|
| plugin file (`.patina-plugin`) | 8 MiB |
| module (`plugin.wasm`) | 4 MiB |
| manifest | 64 KiB |
| memory per call | 32 MiB |
| fuel per call | 500 million (roughly a second of work) |
| time per call | 2 seconds |
| request | 256 KiB (largest channels left out first) |
| answer | 256 KiB |
| failures in a row before the plugin is suspended | 3 |
| installed plugins | 32 |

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
| servers in `[network]` | 8 |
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

## Answers

| What | Limit |
|---|---|
| actions per answer | 4 |
| text of a send | 4096 bytes |
| sends | 5 per 10 seconds |
| status hint | 80 characters, 1 to 300 seconds, one per second |
| hosts | 1000 |
| snippets | 50 |
| rule suggestions | 8 |
| screen and selection in a command | 64 KiB each |

## Network (API 2)

| What | Limit |
|---|---|
| requests per answer | 2 |
| rounds of requests per call | 2 |
| requests per minute per plugin | 10 (refused ones count) |
| path and query of a URL | 2048 bytes |
| headers per request | 8 |
| body of a POST | 16 KiB |
| response body the plugin gets | 64 KiB |
| `state` | 8 KiB |
| connect / request / whole call | 5 / 15 / 30 seconds |

## Channels and rules (API 2)

| What | Limit |
|---|---|
| value of a channel | 16 KiB of JSON |
| publishes per channel | one in 10 seconds |
| rule events | one at a time, 10 a minute |

## Storage (API 3)

| What | Limit |
|---|---|
| the whole store | 16 MiB: keys + values + 32 bytes per entry (a system policy may lower it) |
| a key | 1 to 1024 bytes |

## Repositories (Patina 0.12)

| What | Limit |
|---|---|
| `index.json` | 1 MiB, 500 entries |
| `index.json.minisig`, `minisign.pub` | 4 KiB each |
| plugin file | 8 MiB |
| repository name / address | 60 / 200 characters |
| repositories a user adds | 16 |
