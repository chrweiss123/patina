# The example plugins

Patina's repository has six example plugins and the SDK in
[`examples/plugins`](https://github.com/chrweiss123/patina/tree/main/examples/plugins): a Cargo
workspace of its own, licensed under MIT OR Apache-2.0. CI tests them, builds them for
WebAssembly, checks them with `patina --check-plugin` and publishes them in the [official
repository](../repository.md#the-official-repository).

| Example | Shows | Rights |
|---|---|---|
| [hosts-list](hosts-list.md) | a host source with subtitles and a badge, a suggested rule | `hosts`, `rule.suggest` |
| [send-selection](send-selection.md) | a palette command that reads the selection and types it, a notice, a choice field | `palette`, `screen.read`, `pane.send` (powerful) |
| [alarm-feed](alarm-feed.md) | a timer, HTTPS requests with a token, a channel, the key-value store, notices and desktop notifications, text, choice, list and number fields | `network`, `channel.publish`, `notify` |
| [alarm-hint](alarm-hint.md) | reading another plugin's channel, a header element coloured by state, hosts with badges, number and switch fields | `channel.read`, `status`, `hosts` |
| [github](github.md) | the pane's Git repository, two requests in one answer, an optional token with a second round without it, a header element, a palette command with a notice | `status`, `palette`, `network`, `pane.git` |
| [alarm-list](alarm-list.md) | a template for real plugins: a poll timer, a large answer with gzip, the store, a header element with counters, notices, a layout sidebar (API 5) with tiles, a search field, filter chips and a list of alarms that unfold in place, updated with only what changed, a filter editor form, export and import, a header bar entry, a card and a menu entry on host names | `network`, `panel`, `status`, `palette`, `status.bar`, `hover.host`, `menu.host` |

alarm-list uses plugin API 5 (`api = 5`, Patina 2.3.1), the others API 3 (`api = 3`, Patina 2.0). The tutorial plugin
[hello-plugin](../tutorial.md) is the smallest one: a command, a notice, the `start` call and
the store.

## Build and try them

```sh
git clone https://github.com/chrweiss123/patina
cd patina/examples/plugins
rustup target add wasm32-unknown-unknown
cargo test
cargo build --release --target wasm32-unknown-unknown
patina --plugin-tool pack hosts-list target/wasm32-unknown-unknown/release/hosts_list.wasm hosts-list.patina-plugin
patina --check-plugin hosts-list.patina-plugin
```

Or install them from the official repository: Settings → Plugins → Repositories → **Fetch**,
then **Install** under **Available plugins**.

The pages that follow show each manifest and the whole source, which is taken straight from the
repository, so it is always the current version.
