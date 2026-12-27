# Network in API 3

API 3 keeps the network right as it is in [API 2](network.md): requests go only to the servers
of `[network]` that the user approved, Patina makes them and hands the responses to the plugin.
What changes is the size of what a plugin may get and how long it may wait. Real systems answer
with lists of a megabyte and more, and some take their time; API 3 is made for them.

## Larger answers

| | API 2 | API 3 |
|---|---|---|
| response body the plugin gets | 64 KiB | 16 MiB, up to 64 MiB if the manifest asks |
| gzip | no | asked for and unpacked by Patina |
| connect / request | 5 / 15 seconds | 10 / 60 seconds, 1 to 300 if set |
| whole call with its requests | 30 seconds | 10 minutes |

The limit holds for the body after gzip is undone, and for the compressed transfer too: a small
answer that unpacks to more than the limit (a "zip bomb") is `too-large`, never unpacked further.
An answer over the limit is `too-large` as in API 2.

A `fetched` request holds every response of the round. While it is too large to hand over (two
answers at the limit, with room for escaping), the largest response is replaced by
`too-large`, as in API 2.

## In the manifest

```toml
api = 3
rights = ["network"]

[network]
hosts = ["alarms.example.com"]
max_response_mib = 64   # optional: 1 to 64, default 16
timeout = 120           # optional: seconds per request, 1 to 300, default 60
connect_timeout = 20    # optional: seconds to connect, 1 to 300, default 10
```

These values are part of the network right: the user confirms the right with its servers once
at install, there is no extra prompt for a larger limit. `patina --check-plugin` shows them on
the `network:` line. Before API 3 the three keys refuse the manifest.

## A request's own timeouts

A request may set its own timeouts, in whole seconds from 1 to 300; they replace the manifest's
for this request:

```json
{"fetch":[{"id":"report","url":"https://alarms.example.com/api/v1/report",
           "timeout":180,"connect_timeout":15}]}
```

A value out of range, or one that is not a whole number, refuses the request (`refused`). Every
request still ends when the time of the whole call is used up. In Rust:

```rust
use patina_plugin_sdk::{Fetch, Response};

fn ask() -> Response {
    Response::fetch(
        vec![Fetch::get("report", "https://alarms.example.com/api/v1/report")
            .timeout(180)
            .connect_timeout(15)],
        None,
    )
}
```

API 1 and 2 plugins keep their limits; the fields mean nothing to them.

## Parsing large answers in the sandbox

A call whose request is larger than 256 KiB gets more of everything, in proportion to the
request: memory (128 MiB and six times the request beyond 256 KiB, at most 1 GiB), computing
budget and time (about a tenth of a second more per 512 KiB). A 16 MiB answer can be read and
parsed whole, for example with `serde_json::from_str` into your own types.

- Parse into typed structs rather than `serde_json::Value`: it needs far less memory.
- With answers near 64 MiB, ask for one request per round: two such answers in one `fetched`
  call would not fit the memory.
- What the plugin answers may be large too (16 MiB with API 3, enough for a sidebar of many
  thousand rows), but keep what you need later in the [store](storage.md) rather than parsing
  the whole response again on every call.

## What stays

- HTTPS only to approved servers, no redirects followed, no cookies, the token only to its
  servers, every request in the action log (server, status and size).
- 120 requests a minute per plugin (API 1/2: 10), at most 2 requests per answer and 2 rounds per call.
- An administrator can limit the servers all plugins may reach (`allowed_servers` in the system
  policy).

All the numbers of API 2 and API 3 side by side: [Limits](limits.md#network).
