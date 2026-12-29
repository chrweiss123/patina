# Testing locally

Test in three steps, from fast to real:

1. `cargo test`: the handler natively, without Patina.
2. `patina --check-plugin`: the packed file, the way an install would check it.
3. A Patina of its own with a test profile: the plugin really installed.

## 1. Unit tests with `cargo test`

A handler is a plain function `fn(&Request) -> Response`, so test it like any Rust code. Build
requests with `Request { .. }` or from JSON, and compare the answers:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use patina_plugin_sdk::{Request, Response};

    #[test]
    fn a_status_call_shows_the_count() {
        let request: Request = serde_json::from_str(
            r#"{"api":2,"call":"status","lang":"en",
                "channels":{"alarm-feed.alarms":{"data":{"count":2,"hosts":[]},"updated":1}}}"#,
        )
        .unwrap();
        assert_eq!(handle(&request), Response::status("2 open alarms", 35));
    }
}
```

Test what Patina will send you, not only the happy path:

- every call your plugin offers, and `Call::Other` (an unknown call),
- requests without the optional members (no selection, no channel, no settings),
- `lang` `de` if you translate,
- for network plugins: `fetched` calls with a good response, an HTTP error, each `error` value
  and a body that is not what you expect,
- the limits: a long selection, many hosts, a channel value near 16 KiB.

The SDK's `handle(input, handler)` runs your handler on request bytes and returns the answer
bytes, exactly as the module does, including the error answer for a request it cannot read.

Build the module the same way CI will:

```sh
cargo build --release --target wasm32-unknown-unknown
cargo clippy --target wasm32-unknown-unknown -- -D warnings
```

## 2. `patina --check-plugin`

```sh
patina --check-plugin my-plugin.patina-plugin
echo $?        # 0: all is well
```

It checks the file like an install: the archive, the manifest, the signature and the module.
Then it makes each call the plugin offers once (`hosts`, `snippets`, `status`, `rules`,
`refresh`, `start` for API 3, each command) with the defaults of its settings fields, and
reports the answers. An API 3 plugin gets a store in memory for the check. It installs nothing,
sends no request and reads no token.

```text
plugin: alarm-feed 0.3.0 (Alarm feed)
rights: network, channel.publish, notify
network: alarms.example.com (answers up to 16 MiB, timeout 60 s, connect 10 s, gzip)
token: “API token” in Authorization for alarms.example.com
setting: path “Path of the alarm list” (text, default "/api/v1/alarms")
setting: severity “Count from severity” (choice of minor|major|critical, default "minor")
setting: hosts “Only these hosts” (list, default [])
setting: interval “Ask every (seconds)” (number 10..3600, default 60)
publishes: alarm-feed.alarms
signature: valid, key RWQ…
module: loaded
start: fetch 1 request(s) to alarms.example.com (not sent by --check-plugin)
start: 1 action(s)
result: ok
```

| Line | Meaning |
|---|---|
| `warning: not signed` | fine for testing; sign before you share it |
| `warning: the right … is refused by this version of Patina` | `files` or `programs`, or a right without what it needs |
| `note: reads the screen and … (a powerful plugin)` | the plugin will be marked powerful |
| `…: fetch N request(s) to …` | the requests it asked for; refused ones are errors |
| `…: asks for more requests after they failed (not sent)` | its answer to the failed responses asked again; fine |
| `…: the plugin reported: …` | it answered with `error`; not a failure |
| `error: …` | a problem; the exit code is not 0 |

For requests, the check calls the plugin a second time as if every request had failed
(`"error": "failed"`), so your error handling runs too.

## 3. A Patina of its own with a test profile

To try the plugin for real without touching your own setup, start a separate Patina with its own
folders:

```sh
mkdir -p /tmp/patina-test
XDG_CONFIG_HOME=/tmp/patina-test/config \
XDG_DATA_HOME=/tmp/patina-test/data \
XDG_STATE_HOME=/tmp/patina-test/state \
patina --new-instance
```

Install the plugin there (Settings → Plugins → Install from file). Plugins, their settings, the
remembered keys and the action log all live in these folders. Tokens still go to your system
keyring.

While you test:

- **Activity** at the bottom of Settings → Plugins (and the **Log** tab of the plugin's page)
  shows each action of the plugin with its outcome (`ok`, `refused`, `failed`, `rate-limited`,
  …). The same log is in `$XDG_STATE_HOME/patina/plugins.log`.
- A failing call shows its reason in the log; Patina's own log (Settings → General → Log level
  `debug`) has more.
- After three failures in a row the plugin is suspended: fix it and switch it on again.
- Install a new build over the old one with "Install from file": the review shows both versions.

`patina --no-plugins` starts a Patina without any plugin, if a plugin ever gets in the way.

## Repositories

To check a repository folder before you publish it:

```sh
patina --plugin-tool verify site
```

See [Your own repository](repository.md).
