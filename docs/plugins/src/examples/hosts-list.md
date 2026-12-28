# hosts-list: a host source

`hosts-list` adds three hosts to quick connect, each with a subtitle and one with a badge, and
suggests one rule for them. It is the simplest useful plugin: no commands, no network, no
settings.

**Shows:** the `hosts` call with subtitles and a severity badge, the `rules` call,
`RuleSuggestion`.
**Rights:** `hosts`, `rule.suggest` (both on at install).

## The manifest

```toml
{{#include ../../../../examples/plugins/hosts-list/manifest.toml}}
```

- `api = 3` because subtitles and badges need API 3 (`rule.suggest` needs API 2).
- No `[[command]]`: the plugin only answers the calls Patina makes on its own.

## Walk-through

**Everything is built in.** A plugin has no files, so the list is a constant. A real plugin
could bake an inventory into the module at build time (for example with `include_str!`), or get
it from a server with the `network` right.

**The `hosts` call** comes when Patina loads its host sources. The answer is a list of
`Host`s; `Host::new(name).user(user)` adds a user, `.subtitle(text)` a line under the host in
quick connect and the host cockpit, `.severity(Severity::Info, Some("maintenance"))` a badge
([host extras](../host-extras.md)). The subtitles follow the user's language
(`request.german()`). Patina checks every host (a name ssh would take, a valid user) and drops
the others.

**The `rules` call** comes once after loading. The plugin suggests a rule built with the SDK:

```rust
RuleSuggestion::on_output("disk-full", "Disk full: suggest df -h", "No space left on device")
    .panes("ssh")
    .hosts(&["*.example.org"])
    .suggest("df -h")
```

When a command on one of the example hosts reports a full disk, the rule puts `df -h` into the
input line. `suggest` never sends anything; the user accepts the rule in Settings → Rules first.

**Every other call** gets `Response::empty()`.

**The test** calls `handle` natively for `hosts`, `rules` and `status`.

## The whole source

```rust
{{#include ../../../../examples/plugins/hosts-list/src/lib.rs}}
```
