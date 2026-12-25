# alarm-feed: network and a channel

`alarm-feed` fetches the open alarms from a monitoring server every minute, with an API token
that Patina keeps in the keyring, and publishes a summary in its channel for other plugins. It
shows nothing itself; [alarm-hint](alarm-hint.md) does. `alarms.example.com` stands for your own
server.

**Shows:** `refresh_interval`, a request with the token, the `fetched` call, error handling,
`publish`, text, choice and list fields.
**Rights:** `network` (starts off, and so does the server), `channel.publish`.

## The manifest

```toml
{{#include ../../../../examples/plugins/alarm-feed/manifest.toml}}
```

- `refresh_interval = 60`: a `refresh` call every minute.
- `[network]` names the one server; the user approves it.
- `[secret]`: one token, sent as `Authorization: Bearer <token>`, only to that server.
- Three settings fields: `path` (a text with a `pattern`, so only a safe path can be saved),
  `severity` (a choice), `hosts` (a list, empty by default).
- `[[channel]]` declares the channel `alarms`; its full name is `alarm-feed.alarms`.

## Walk-through

**Round 1: ask.** A `refresh` call answers with one request, nothing else:

```rust
Call::Refresh => Response::fetch(
    vec![Fetch::get(REQUEST, &url(request))
        .secret()
        .header("accept", "application/json")],
    None,
),
```

`.secret()` asks Patina to add the token. The URL uses the `path` setting, with a fallback.

**Round 2: publish.** Patina makes the request and calls again with `fetched` and `for` =
`refresh`. The answer publishes the summary:

```rust
Call::Fetched("refresh") => Response::publish(
    CHANNEL,
    summary(request.response(REQUEST), &Filter::of(request)),
),
```

Publishing is allowed here because the `fetched` call follows a `refresh`, not a command.

**Every outcome is published.** `summary()` turns each case into channel data, so readers can
tell the user what is wrong:

| Response | Published |
|---|---|
| 200 with the expected JSON | `{"count": 2, "hosts": ["cam-7.example.org", …]}` |
| 401 or 403 | `{"count": null, "error": "unauthorized"}` |
| `secret-missing`, `secret-unavailable` | `{"count": null, "error": "no-token"}` |
| `secret-locked` | `{"count": null, "error": "locked"}` |
| anything else | `{"count": null, "error": "unavailable"}` |

**Settings filter the alarms.** `Filter::of()` reads `severity` and `hosts`; alarms below the
severity or of other hosts do not count.

**Server data is untrusted.** Host names that cannot be host names are left out, each host is
named once, at most 50: the value stays well below the channel limit of 16 KiB (a test checks it
with 500 long names).

**The tests** build `fetched` requests from JSON for every case above, without a server.

## The whole source

```rust
{{#include ../../../../examples/plugins/alarm-feed/src/lib.rs}}
```
