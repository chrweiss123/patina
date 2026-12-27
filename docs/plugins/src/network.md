# Network

A plugin has no network of its own, also with the right `network`. It answers with the requests
it wants; Patina checks them, makes them in the background and calls the plugin again with the
responses (API 2 and 3). This page describes the rules every API shares; API 3 raises the sizes
and timeouts and adds gzip: see [Network in API 3](network-v3.md).

```text
 Patina ── refresh ──────────────────────────────▶ plugin
        ◀── {"fetch":[{"id":"alarms","url":…}]} ──
 checks, makes the request (adds the token)
        ── fetched {"responses":[{"id":"alarms","status":200,"body":…}]} ──▶
        ◀── {"actions":[{"publish":…}]} ──────────
```

## In the manifest

```toml
api = 2
rights = ["network"]
refresh_interval = 60                     # optional: a refresh call every 60 seconds

[network]
hosts = ["alarms.example.com", "x.example:8443"]
```

- `hosts`: 1 to 8 servers, DNS names with an optional port (default 443). No IP addresses, no
  wildcards, no paths.
- The right `network` and `[network]` come together: one without the other is refused.
- Each server has a switch of its own, in the review or on the plugin's page. In the install
  review every server is ticked (the review is the one confirmation; the user can untick one).
  An update signed with the same key keeps the approvals and ticks new servers; one from
  another publisher starts with every server off.

## Asking for requests

Answer a `command`, `status` or `refresh` call (API 3 also `start`, `timer`, `panel` and `file`)
with `fetch` (and nothing else but `state`):

```json
{"fetch":[{"id":"alarms","method":"GET",
           "url":"https://alarms.example.com/api/v1/alarms?state=open",
           "headers":{"accept":"application/json"},"secret":true}],
 "state":"anything"}
```

| Member | Rules |
|---|---|
| `id` | a name for the response: `[a-z0-9-]`, unique in the answer |
| `method` | `GET` or `POST` |
| `url` | `https://` to an approved server and port; no user, no fragment; path and query at most 2048 bytes |
| `headers` | at most 8 of `accept`, `accept-language`, `content-type`, `if-none-match`, `if-modified-since` and `x-*` |
| `body` | POST only: text, at most 16 KiB |
| `secret` | `true`: the `[secret]` token; `"<key>"`: the token of a secret settings field ([Secrets](secrets.md)) |
| `state` | text you get back in the `fetched` call, at most 8 KiB |

At most 2 requests per answer. In Rust:

```rust
use patina_plugin_sdk::{Fetch, Response};

fn ask() -> Response {
    Response::fetch(
        vec![Fetch::get("alarms", "https://alarms.example.com/api/v1/alarms?state=open")
            .header("accept", "application/json")
            .secret()],
        Some("page 1"),
    )
}
```

## Getting the responses

Patina calls the plugin again with `call` = `fetched`:

```json
{"api":2,"call":"fetched","for":"refresh","lang":"en","state":"anything",
 "responses":[{"id":"alarms","status":200,"type":"application/json","body":"{…}"},
              {"id":"other","error":"timeout"}]}
```

- `for` is the call the requests belong to: `command`, `status` or `refresh` (API 3 also
  `start`, `timer` and `panel`; after a `file` call it says `command`). The answer to
  `fetched` counts as the answer to that call: it may hold what that call may hold.
- It may ask for requests once more: at most two rounds of requests per call.
- A response has `status`, `type`, `body` (text, at most 64 KiB; API 3: 16 MiB or the
  manifest's `max_response_mib`) and `location` for a redirect,
  which Patina never follows; or an `error`:

| `error` | Meaning |
|---|---|
| `refused` | the request broke a rule, or the server is not approved |
| `rate-limited` | more than 10 requests in a minute (API 3: 120) |
| `timeout` | the server took too long |
| `tls` | the certificate was not valid |
| `connect` | no connection |
| `too-large` | the body was larger than 64 KiB (API 3: its limit, also after unpacking gzip) |
| `not-text` | the body was not text |
| `secret-missing` | the request wants a token, but none is saved |
| `secret-locked` | the keyring is locked (background requests never ask to unlock it) |
| `secret-unavailable` | there is no keyring |
| `failed` | anything else |

Network errors are answers for the plugin, never failures. Handle each of them, for example by
publishing or showing what went wrong. In Rust:

```rust
use patina_plugin_sdk::{FetchResponse, Request, Response};

fn fetched(request: &Request) -> Response {
    match request.response("alarms") {
        Some(response) if response.ok() => {
            let body: Option<serde_json::Value> = response.json();
            Response::status(if body.is_some() { "Alarms fetched" } else { "Not JSON" }, 10)
        }
        Some(FetchResponse { status: Some(401 | 403), .. }) => Response::status("Token refused", 10),
        Some(FetchResponse { error: Some(error), .. }) => Response::status(error, 10),
        _ => Response::status("No answer", 10),
    }
}
```

## What Patina does

- HTTPS only. Certificates are checked against the system's CA bundle.
- Redirects are never followed: a 3xx comes back with `location`; a new request to that place
  passes the same checks.
- No cookies, no compression (API 3: gzip, unpacked by Patina). The proxy comes from the
  environment.
- Patina rebuilds the URL from the checked parts.
- Limits (API 2): 10 requests a minute per plugin (refused ones count), 5 seconds to connect,
  15 seconds per request, 30 seconds for a whole call with its requests. API 3: 120 requests a
  minute, 10 / 60 seconds, 10 minutes ([Network in API 3](network-v3.md)).
- Every request is in the action log: server, status, size and whether a token went along.
  Never the path, query, headers or body.
- Revoking a server, removing the token, switching the plugin off or removing it ends its
  running requests at once.
- An administrator can limit the servers all plugins may reach (`allowed_servers` in the system
  policy).

## Testing without a server

`patina --check-plugin` reports the requests your plugin asks for (and refuses the ones Patina
would refuse) but never sends them: it calls the plugin again as if every request had failed.
Test the handling of real responses natively with `cargo test`, by building `fetched` requests
yourself (see the tests of [alarm-feed](examples/alarm-feed.md)).
