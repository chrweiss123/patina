# alarm-hint: reading a channel

`alarm-hint` reads what [alarm-feed](alarm-feed.md) publishes, shows it as a hint in the header
("3 open alarms: cam-7, cam-9, db-1 …") and offers the hosts with alarms in quick connect. It
needs neither the network nor a token.

**Shows:** `reads` and `channel.read`, `status_interval`, a host source fed by a channel, number
and switch fields, texts in English and German.
**Rights:** `channel.read`, `status`, `hosts` (all on at install; the channel starts on).

## The manifest

```toml
{{#include ../../../../examples/plugins/alarm-hint/manifest.toml}}
```

- `reads = ["alarm-feed.alarms"]`: the channel it reads; the user approves it in the review.
- `status_interval = 30`: a `status` call every 30 seconds.
- Two settings fields: `min-count` (a number from 1 to 1000) and `show-zero` (a switch).

## Walk-through

**The channel comes with every request.** No call is needed to read it:
`request.channel("alarm-feed.alarms")` has the data of the last publish, or nothing (alarm-feed
not installed, not running yet, or the channel not approved). The plugin reads it into its own
type and ignores data in another format:

```rust
let alarms = request
    .channel(FEED)
    .and_then(|data| Alarms::deserialize(data).ok());
```

**Status: a hint.** Each `status` call turns the data into a hint that stays 35 seconds, a little
longer than the interval, so it does not flicker. The settings decide from how many alarms on it
shows, and whether "No open alarms" shows too. Problems of the feed (`no-token`, `locked`, …)
always show, in the user's language.

**Hosts: quick connect.** The `hosts` call answers with the hosts of the alarms. Patina checks
them again, like every host of a plugin.

**The tests** build requests with channel data and settings from JSON, in English and German.

## The whole source

```rust
{{#include ../../../../examples/plugins/alarm-hint/src/lib.rs}}
```
