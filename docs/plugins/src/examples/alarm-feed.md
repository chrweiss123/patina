# alarm-feed: a timer, network, a channel and the store

`alarm-feed` fetches the open alarms from a monitoring server on a timer of its own (every
minute by default), with an API token that Patina keeps in the keyring, and publishes a summary
in its channel for other plugins. It remembers the alarms it has seen in its key-value store and
announces new ones with a notice and a desktop notification. The open alarms in the header are
the job of [alarm-hint](alarm-hint.md). `alarms.example.com` stands for your own server.

**Shows:** the `start` call and a timer, a request with the token, the `fetched` call, error
handling, `publish`, the key-value store, a notice and a desktop notification, text, choice,
list and number fields.
**Rights:** `network` (starts off, and so does the server), `channel.publish`, `notify`.

## The manifest

```toml
{{#include ../../../../examples/plugins/alarm-feed/manifest.toml}}
```

- `api = 3`: timers, the store, notices and desktop notifications need API 3.
- `timer_min_interval = 10`: the plugin's timers never tick more often than every 10 seconds,
  as often as a channel takes a value.
- `notify`: the right for desktop notifications, confirmed with the others at install. Notices
  need no right.
- `[network]` names the one server; the user approves it.
- `[secret]`: one token, sent as `Authorization: Bearer <token>`, only to that server.
- Four settings fields: `path` (a text with a `pattern`, so only a safe path can be saved),
  `severity` (a choice), `hosts` (a list, empty by default), `interval` (a number of seconds
  from 10 to 3600).
- `[[channel]]` declares the channel `alarms`; its full name is `alarm-feed.alarms`.

## Walk-through

**Round 1: ask.** The `start` call (once after loading) and every tick of the timer `poll`
answer with one request, nothing else:

```rust
Call::Start | Call::Timer(TIMER) => Response::fetch(
    vec![Fetch::get(REQUEST, &url(request))
        .secret()
        .header("accept", "application/json")],
    None,
),
```

`.secret()` asks Patina to add the token. The URL uses the `path` setting, with a fallback.
Asking in the `start` call already means the first list comes at once, not a minute later.

**Round 2: publish, announce, set the timer.** Patina makes the request and calls again with
`fetched` and `for` = `start` or `timer`. The answer publishes the summary, adds the news and
sets the timer:

```rust
Call::Fetched("start" | "timer") => {
    let filter = Filter::of(request);
    let (data, news) = match counted(request.response(REQUEST), &filter) {
        Ok(alarms) => (summary(&alarms), news(&alarms, request.german())),
        Err(error) => (failed(error), Vec::new()),
    };
    Response::publish(CHANNEL, data)
        .with_actions(news)
        .timer(TIMER, interval(request))
}
```

Publishing is allowed here because the `fetched` call follows a background call, not a command.
An answer that asks for requests may not hold timers, so the timer goes into this one. Setting
the same interval again keeps the timer's schedule; a changed `interval` setting starts it anew
from this answer on, without any extra call.

**Every outcome is published.** `summary()` turns each case into channel data, so readers can
tell the user what is wrong:

| Response | Published |
|---|---|
| 200 with the expected JSON | `{"count": 2, "hosts": ["cam-7.example.org", …], "worst": "major"}` (`worst`: the highest severity, `null` if none has one) |
| 401 or 403 | `{"count": null, "error": "unauthorized"}` |
| `secret-missing`, `secret-unavailable` | `{"count": null, "error": "no-token"}` |
| `secret-locked` | `{"count": null, "error": "locked"}` |
| anything else | `{"count": null, "error": "unavailable"}` |

**What is new.** `news()` reads the keys of the alarms of the last list from the store
(`store::get_json("seen")`; an alarm's `id`, or its host and text) and writes the keys of this
list back. Alarms that were not there before give one notice (warning or error by their
severity, with up to three host names) and one desktop notification. The first list after the
install only fills the store, so the user does not get every open alarm as news; after a restart
of Patina the store is still there. When the request fails, nothing is written, so the next good
list compares with the last good one.

**Settings filter the alarms.** `Filter::of()` reads `severity` and `hosts`; alarms below the
severity or of other hosts do not count.

**Server data is untrusted.** Host names that cannot be host names are left out, each host is
named once, at most 50: the value stays well below the channel limit of 16 KiB (a test checks it
with 500 long names).

**The tests** build `fetched` requests from JSON for every case above, without a server. The
SDK's store works in memory in native tests, so the news are tested the same way.

## The whole source

```rust
{{#include ../../../../examples/plugins/alarm-feed/src/lib.rs}}
```
