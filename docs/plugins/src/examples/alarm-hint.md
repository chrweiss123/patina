# alarm-hint: reading a channel

`alarm-hint` reads what [alarm-feed](alarm-feed.md) publishes, shows it in its own header
element ("3 open alarms: cam-7, cam-9, db-1 …", red for a critical alarm) and offers the hosts
with alarms in quick connect, each with a badge. It needs neither the network nor a token.

**Shows:** `reads` and `channel.read`, `status_interval`, a header element with icon, colour and
tooltip, a host source fed by a channel with subtitles and badges, number and switch fields,
texts in English and German.
**Rights:** `channel.read`, `status`, `hosts` (all on at install; the channel starts on).

## The manifest

```toml
{{#include ../../../../examples/plugins/alarm-hint/manifest.toml}}
```

- `reads = ["alarm-feed.alarms"]`: the channel it reads; the user approves it in the review.
- `api = 3`: the header element and the badges need API 3.
- `status_interval = 30`: a `status` call every 30 seconds. (A timer would do as well; the
  `status` call fits, since the header element belongs to the right `status` anyway.)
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

**Status: the header element.** Each `status` call turns the data into the plugin's element in
the header. Unlike a status hint it stays until the plugin changes it, so it never flickers:

```rust
let header = Header::new(&text, tone).icon("bell");
```

The colour follows `worst` of the channel: `Tone::Error` (red) for a critical alarm,
`Tone::Warning` (copper) for a major one, else `Tone::Info`. The header shows the first host
names, the tooltip up to 20 full names. The settings decide from how many alarms on it shows,
and whether a green "No open alarms" (`Tone::Ok`, icon `check`) shows too; otherwise
`Response::header(None)` takes the element away. Problems of the feed (`no-token`, `locked`, …)
always show, as a warning with the icon `alert`, in the user's language.

**Hosts: quick connect.** The `hosts` call answers with the hosts of the alarms, each with the
subtitle "Open alarm (alarm-feed)" and a badge ([host extras](../host-extras.md)):

```rust
Host::new(name)
    .subtitle(subtitle)
    .severity(Severity::Warning, Some(badge))
```

Patina checks them again, like every host of a plugin.

**The tests** build requests with channel data and settings from JSON, in English and German.

## The whole source

```rust
{{#include ../../../../examples/plugins/alarm-hint/src/lib.rs}}
```
