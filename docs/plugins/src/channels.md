# Data channels

Plugins can share small JSON values with each other through channels (API 2). One plugin
publishes, others read. Typical use: one plugin fetches data from a server (it has the network
and the token), another shows it (it needs neither).

```text
 alarm-feed ── publish ──▶ channel "alarm-feed.alarms" ──▶ alarm-hint (reads it)
 (network, token)                                          (status, hosts)
```

## Publishing

Declare each channel in the manifest and ask for the right `channel.publish`:

```toml
rights = ["network", "channel.publish"]

[[channel]]                               # at most 4
name = "alarms"                           # like a plugin name; full name "alarm-feed.alarms"
description = "Open alarms: count and affected hosts"   # at most 120 characters
description_de = "Offene Alarme: Anzahl und betroffene Hosts"
```

Then publish from the answer to a `status` or `refresh` call (or the `fetched` call that follows
one):

```json
{"actions":[{"publish":{"channel":"alarms","data":{"count":2,"hosts":["cam-7.example.org"]}}}]}
```

In Rust: `Response::publish("alarms", json!({"count": 2}))`.

Rules:

- `channel` is the short name from the manifest; Patina adds the plugin's name. A plugin can
  only publish in its own channels.
- `data` is any JSON value, at most 16 KiB.
- One value per channel in 10 seconds.
- Never from a command (or a command's `fetched` call). What a pane shows therefore cannot flow
  into a channel. A `publish` in the answer to a command is refused as a whole.

## Reading

List the channels in `reads` and ask for `channel.read`:

```toml
rights = ["channel.read", "status"]
reads = ["alarm-feed.alarms"]             # 1 to 4 channels of other plugins
```

The user approves each channel in the install review (they start on) and can switch it off in
the plugin's page. Every request of an API 2 plugin except `fetched` carries the channels it may
read that hold data: its own and the approved ones from `reads`:

```json
{"api":2,"call":"status","lang":"en",
 "channels":{"alarm-feed.alarms":{"data":{"count":2,"hosts":["cam-7.example.org"]},"updated":1766500000}}}
```

`updated` is the time of the publish (Unix seconds). In Rust:

```rust
use patina_plugin_sdk::Request;
use serde::Deserialize;

#[derive(Deserialize)]
struct Alarms {
    count: Option<u64>,
}

fn open_alarms(request: &Request) -> Option<u64> {
    let data = request.channel("alarm-feed.alarms")?;
    Alarms::deserialize(data).ok()?.count
}
```

## Good to know

- Channels live in memory only. They are empty until their plugin publishes, and they go when
  it stops. A reader must cope with a missing channel.
- A reader cannot rely on the publisher's format: check it, and ignore what you do not
  understand.
- A request that would be larger than 256 KiB leaves out its largest channels.
- Publishing is logged with the size, reading with the number of new values, never the data.
- A plugin's own channels are in its requests too: an easy way to remember the last result
  between calls.
- Reading adds no way out: a reader can only do with the data what its other rights allow. A
  reader that also has `network` could send what it reads to its servers; that is why each
  channel is approved per reader.
- Document your channel's format for other authors (the example `alarm-feed` does it in its
  source).
